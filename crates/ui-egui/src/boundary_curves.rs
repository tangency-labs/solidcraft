//! The curves of a Boundary Surface network as the dialog lists them (#24168). An open list of
//! Curves or Cross curves shows one row per curve, not per pick, named as the command's messages
//! name it (U1, U2, … and V1, V2, …). A curve on a body's edges has its own continuity and tangent
//! strength inside its reference card; one of a sketch chooses there whether it lies in a mirror
//! plane (`mirror_edges`, #40202). While a list is open each curve shows its name as a tag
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

/// Whether input `i` lists its curves (a Boundary Surface's network) instead of its picks. A loop
/// patch lists its picks as every dialog does: the command names its curves by their ids. Picks
/// that make no curves list as picks too, so each can be removed.
pub(crate) fn lists_curves(groups: &Groups, s: &Session, kind: &Kind, inputs: &[SelInput], i: usize) -> bool {
    match kind {
        Kind::Surface(Surf::Boundary { join, .. }) => {
            i < 2 && crate::dialogs_surface::boundary_loop(s, *join, inputs).is_none() && groups.grouped(s, inputs, i).is_ok()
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

/// The setting a curve made of `picks` (of input `input`) reads: its first pick's that has one.
fn setting<'a>(settings: &'a [CurveSetting], input: usize, picks: &[&Sel]) -> Option<&'a CurveSetting> {
    picks.iter().find_map(|x| settings.iter().find(|s| s.holds(input, x)))
}

/// A typed strength as the command is sent it: none for 1.
pub(crate) fn sent_strength(strength: &str) -> Option<String> {
    let t = strength.trim();
    (!is_one(t)).then(|| t.to_string())
}

/// What the command is sent for a curve on a body's edges: its continuity, and its tangent
/// strength while it is tangent or curvature and not 1.
pub(crate) fn sent(settings: &[CurveSetting], global: Continuity, input: usize, picks: &[&Sel]) -> (Continuity, Option<String>) {
    let own = setting(settings, input, picks);
    let g = own.and_then(|s| s.continuity).unwrap_or(global);
    let strength = own.filter(|_| g != Continuity::G0).and_then(|s| sent_strength(&s.strength));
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

/// The selection inputs of a Boundary Surface, each with its list of curves under it while it is
/// open. Whether Enter was pressed in a strength.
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
    let has_settings = matches!(&d.kind, Kind::Surface(Surf::Boundary { curves, mirrors, .. }) if !curves.is_empty() || !mirrors.is_empty());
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
    if let Kind::Surface(Surf::Boundary { curves, mirrors, .. }) = &mut d.kind {
        for (i, picks) in &joined {
            let picks: Vec<&Sel> = picks.iter().collect();
            spread(curves, *i, &picks);
            crate::mirror_edges::spread(mirrors, *i, &picks);
        }
        crate::mirror_edges::retain(mirrors, inputs);
        curves.retain(|s| items(inputs, s.input).iter().any(|x| s.holds(s.input, x)));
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

/// Input `i`'s open list: a row per curve with its remove button and, under a curve on a body's
/// edges, its continuity and (tangent or curvature) its tangent strength. Whether Enter was
/// pressed in a strength.
fn rows(app: &SolveApp, d: &mut Dialog, host: &mut impl ToolBody, i: usize) -> bool {
    let s = &app.session;
    if d.listed != Some(i) || !lists_curves(&d.boundary_groups, s, &d.kind, &d.inputs, i) {
        return false;
    }
    let listed = curves(&d.boundary_groups, s, &d.inputs, i);
    let picks: Vec<Sel> = items(&d.inputs, i).to_vec();
    let label = d.inputs.get(i).map_or("", |inp| inp.label);
    let Kind::Surface(Surf::Boundary { continuity: global, curves: settings, mirrors, .. }) = &mut d.kind else { return false };
    let orders = crate::dialogs_surface::boundary_orders();
    // The shared continuity picker's labels and hover text, as the Continuity row shows them.
    let levels = crate::dialogs_surface::levels(&orders);
    // Mirror Plane comes after them (#40202). A sketch's curve has no face beside it: of the
    // levels it takes Position alone.
    let tip = crate::mirror_edges::help(levels, None);
    let labels: Vec<&str> = levels.labels().iter().copied().chain([crate::mirror_edges::MIRROR_PLANE]).collect();
    let on_sketch = [solidcraft_ui_intent::continuity::label(Continuity::G0.order()), crate::mirror_edges::MIRROR_PLANE];
    let sketch_tip = crate::mirror_edges::help(crate::dialogs_surface::levels(&[Continuity::G0]), None);
    let (min, max) = (solidcraft_engine::kernel::MIN_TANGENT_STRENGTH, solidcraft_engine::kernel::MAX_TANGENT_STRENGTH);
    let strength_tip = tr!("ui.boundary_strength_tip", min = &min.to_string(), max = &max.to_string());
    let mut drafts: Vec<_> = listed
        .iter()
        .map(|curve| {
            let sels: Vec<_> = curve.picks.iter().filter_map(|k| picks.get(*k)).collect();
            let own = setting(settings, i, &sels).cloned();
            let mirror = crate::mirror_edges::of(mirrors, i, &sels).cloned();
            let edges = matches!(curve.chain, Chain::Edges { .. });
            let level = if edges { own.as_ref().and_then(|own| own.continuity).unwrap_or(*global) } else { Continuity::G0 };
            let before = if mirror.is_some() { None } else { Some(level) };
            let strength = mirror.as_ref().map(|m| m.strength.clone()).or_else(|| own.as_ref().map(|own| own.strength.clone())).unwrap_or_default();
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
                meets_id: format!("bo_meets_{name}"),
                strength_label: tr!("ui.boundary_curve_strength", curve = name),
                warning: invalid.then(|| tr!("ui.boundary_strength_out_of_range", curve = name, min = &min.to_string(), max = &max.to_string())),
                selected: match before {
                    Some(before) => orders.iter().position(|g| *g == before).unwrap_or_default(),
                    None if edges => orders.len(),
                    None => 1,
                },
                before,
                own,
                mirror,
                typed: strength.clone(),
                strength,
                meets: meets(app, name),
                removed: false,
                hovered: false,
                focused: false,
            }
        })
        .collect();
    let mut fields = Vec::new();
    for (draft, curve) in drafts.iter_mut().zip(&listed) {
        let (labels, tip): (&[&str], &str) = if matches!(curve.chain, Chain::Edges { .. }) { (&labels, &tip) } else { (&on_sketch, &sketch_tip) };
        let mut children = vec![Field::choice(&draft.continuity_id, &draft.continuity_label, &mut draft.selected, labels).with_help(tip)];
        if draft.before != Some(Continuity::G0) {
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
        if let Some(text) = &draft.meets {
            children.push(Field::hint(&draft.meets_id, text));
        }
        fields.push(
            Field::reference_card(&draft.key, &draft.summary, "surface_boundary", true, children)
                .with_card_hover(&mut draft.hovered)
                .with_card_delete(solidcraft_ui_intent::form::CardDelete {
                    tooltip: solidcraft_ui_text::tr_label("Remove"),
                    target: &draft.delete_target,
                    clicked: &mut draft.removed,
                }),
        );
    }
    let enter =
        render(host, [Field::accessory(&format!("boundary_curves_{i}"), Accessory::Scroll { visible_rows: 10, children: fields, from_top: false })]);
    let mut hovered = None;
    let mut remove = None;
    for (draft, curve) in drafts.into_iter().zip(&listed) {
        let sels: Vec<_> = curve.picks.iter().filter_map(|k| picks.get(*k)).collect();
        if draft.hovered || solidcraft_ui_registry::count_of(&format!("dialog:list:{}:hovered", draft.id)) == Some(1.0) {
            hovered = sels.first().map(|x| (*x).clone());
        }
        if draft.removed {
            remove = Some(sels.iter().map(|x| (*x).clone()).collect::<Vec<_>>());
        }
        let edges = matches!(curve.chain, Chain::Edges { .. });
        let g = if edges { orders.get(draft.selected).copied() } else { (draft.selected == 0).then_some(Continuity::G0) };
        if g == draft.before && draft.typed == draft.strength {
            continue;
        }
        let side = g.is_none().then(|| (draft.strength.clone(), draft.mirror.map(|m| m.side).unwrap_or_default()));
        crate::mirror_edges::set(mirrors, i, &sels, side);
        if let (true, Some(g)) = (edges, g) {
            let continuity = if Some(g) == draft.before { draft.own.and_then(|v| v.continuity) } else { chosen(g, *global) };
            set(settings, i, &sels, continuity, draft.strength);
        }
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

/// How the previewed surface meets the faces beside curve `name`, the worst over its edges: the gap,
/// the angle and the curvature difference, as the continuity analysis measures them (#40199).
/// `None` for a curve with Position, and while no preview shows.
fn meets(app: &SolveApp, name: &str) -> Option<String> {
    let side = app.preview.boundary_sides.iter().find(|side| side.curve == name)?;
    let worst = |of: fn(&solidcraft_engine::kernel::SeamReport) -> f64| side.report.seams.iter().map(of).reduce(f64::max);
    let (scale, unit) = crate::prefs::unit_scale(&app.session.doc.units);
    Some(tr!(
        "ui.boundary_curve_meets",
        gap = &crate::prefs::show_mm(app, worst(|s| s.gap_mm.value)?, 1),
        angle = &format!("{:.3}°", worst(|s| s.normal_angle_deg.value)?),
        curvature = &format!("{:.5} /{unit}", worst(|s| s.curvature_jump_per_mm.value)? / scale)
    ))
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
struct CurveDraft {
    id: String,
    key: String,
    delete_target: String,
    summary: String,
    continuity_id: String,
    continuity_label: String,
    strength_id: String,
    strength_label: String,
    /// How the previewed surface meets the faces beside it ([`meets`]).
    meets: Option<String>,
    meets_id: String,
    warning: Option<String>,
    selected: usize,
    /// The level its row showed; none: Mirror Plane.
    before: Option<Continuity>,
    own: Option<CurveSetting>,
    mirror: Option<crate::mirror_edges::Mirrored>,
    /// The strength its row showed, before what is typed now.
    typed: String,
    strength: String,
    removed: bool,
    hovered: bool,
    focused: bool,
}

/// While a list of a network's curves is open, each curve's name as a tag at its middle in the
/// view, so a row (and a message that names a curve) can be told on the model. Tags follow the
/// camera through `proj`; the snap badges' look.
pub(crate) fn draw_tags(app: &SolveApp, painter: &egui::Painter, proj: &crate::viewport::Proj) {
    let Some(d) = app.dialog.as_ref() else { return };
    let s = &app.session;
    if !d.listed.is_some_and(|i| lists_curves(&d.boundary_groups, s, &d.kind, &d.inputs, i)) {
        return;
    }
    let t = Tokens::get();
    let font = egui::FontId::proportional(t.font_small);
    for i in 0..d.inputs.len().min(2) {
        let picks = items(&d.inputs, i);
        for c in curves(&d.boundary_groups, s, &d.inputs, i) {
            let sels: Vec<&Sel> = c.picks.iter().filter_map(|k| picks.get(*k)).collect();
            let Some(at) = middle(s, &sels).and_then(|p| proj.to_screen(p)) else { continue };
            let galley = painter.layout_no_wrap(c.name.clone(), font.clone(), t.accent);
            let rect = egui::Rect::from_center_size(at, galley.size() + egui::vec2(t.space_8, t.space_4));
            painter.rect_filled(rect, t.radius_sm, t.glyph_bg);
            painter.rect_stroke(rect, t.radius_sm, egui::Stroke::new(1.0, t.accent), egui::StrokeKind::Inside);
            painter.galley(rect.center() - galley.size() / 2.0, galley, t.accent);
            crate::scenario::publish_rect(&format!("viewport:curve_tag:{}", c.name), rect);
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
            Sel::SketchCurve { .. } => pieces.push(sketch_curve(s, x)?),
            _ => {}
        }
    }
    let line = joined(pieces);
    (!line.is_empty()).then(|| crate::selection::polyline_mid(&line))
}

/// Points of the sketch curve picked by `x`, from its start to its end, each on the curve itself,
/// where the design shows it.
pub(crate) fn sketch_curve(s: &Session, x: &Sel) -> Option<Vec<Vec3>> {
    let Sel::SketchCurve { id, .. } = x else { return None };
    let st = crate::open_meshing::session_world(s);
    let ss = st.sketch(crate::dialogs::picks_sketch_in(s, std::slice::from_ref(x), None)?)?;
    let Some(ci) = ss.sketch.curve_index(id) else {
        return Some(ss.sketch.wire_index(id).and_then(|wi| ss.sketch.wires.get(wi))?.pts.clone());
    };
    let steps = 8;
    let segs = ss.sketch.segs(ci);
    let pts = segs.iter().flat_map(|g| (0..=steps).map(move |k| g.point_at(f64::from(k) / f64::from(steps))));
    Some(pts.map(|p| ss.plane.to_world(p)).collect())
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
