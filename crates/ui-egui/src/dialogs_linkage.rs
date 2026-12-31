//! Linkage Layout and Fit Part to Link (#44939). The first groups the points of a sketch into
//! links and joins them where a pin is ticked; the second puts a part in a link's place, after
//! comparing the path of a point with the link and with the part. Both preview what OK runs; the
//! comparison (`linkage.compare`) runs as Motion Trace's path does, on a copy off the window
//! thread, and is drawn in the viewport.

use std::collections::BTreeMap;
use std::sync::Arc;

use cad_values::Vec3;
use egui::{Pos2, Stroke};
use serde_json::{Value, json};
use solidcraft_engine::cmd::{fit_report, link_pins, meeting_points, points_on_guide};
use solidcraft_engine::doc::{BomType, expr};
use solidcraft_engine::schema::linkage::FitReport;
use solidcraft_engine::{Sel, Session};
use solidcraft_theme::Tokens;
use solidcraft_ui_intent::form::CardDelete;

use super::trace::{self, POLL, TraceForm, Tracing};
use super::{Asm, Hover, SNAPS, SnapKind, SnapPt, glyph, placed_snap, sel_items, snap_in};
use crate::SolveApp;
use crate::dialogs::tool_body::ToolBody;
use crate::dialogs::{Dialog, Kind, shown_error};
use crate::selection::{POINTS, SKETCH_LINES, SelInput};
use crate::tool_form::{Field, Numeric};
use crate::viewport::Proj;

#[path = "dialogs_linkage_inputs.rs"]
pub(crate) mod inputs;

const MARKER: &str = "linkage.marker";

// ---- Linkage Layout ----

/// A link of the layout: its name and length as typed, and the sketch points it groups.
#[derive(Clone, Debug, Default)]
struct LinkDraft {
    name: String,
    length: String,
    points: Vec<String>,
}

impl LinkDraft {
    fn name(&self, index: usize) -> String {
        if self.name.trim().is_empty() { format!("Link {}", index + 1) } else { self.name.trim().to_string() }
    }
}

#[derive(Clone, Debug, Default)]
pub struct LayoutForm {
    /// The links made so far; the points picked now are the next one's.
    links: Vec<LinkDraft>,
    next: LinkDraft,
    /// The places ticked as pins, by the point that names them.
    pins: Vec<String>,
    /// For each guide line: which of the points on it slides, and the link that carries the line.
    guides: BTreeMap<String, (usize, usize)>,
    /// The sketch the links made so far are from.
    sketch: Option<u64>,
    /// How many independent inputs are left, as the last preview had it.
    inputs: Option<String>,
}

pub fn layout_start() -> (LayoutForm, Vec<SelInput>) {
    let inputs = vec![
        SelInput::new("linkage.ground", POINTS, true),
        SelInput::new("linkage.link_points", POINTS | SKETCH_LINES, true),
        SelInput::new("linkage.guide_lines", SKETCH_LINES, true),
    ];
    (LayoutForm::default(), inputs)
}

/// The sketch and the points of an input's picks: a line stands for its two ends, or for itself.
fn picked(inputs: &[SelInput], input: usize, ends: bool) -> Vec<(u64, String)> {
    let mut points = Vec::new();
    for sel in sel_items(inputs, input) {
        match sel {
            Sel::SketchPoint { id } => {
                if let Some((sketch, point)) = id.split_once(':')
                    && let Ok(sketch) = sketch.parse()
                {
                    points.push((sketch, point.to_string()));
                }
            }
            Sel::PlacedSketchPoint { sketch, id, .. } => points.push((*sketch, id.clone())),
            Sel::ExternalSketchCurve { sketch, id } | Sel::SketchCurve { id, sketch: Some(sketch) } if ends => {
                points.extend(["start", "end"].map(|end| (*sketch, format!("{id}.{end}"))));
            }
            Sel::ExternalSketchCurve { sketch, id } | Sel::SketchCurve { id, sketch: Some(sketch) } => points.push((*sketch, id.clone())),
            _ => {}
        }
    }
    let mut kept: Vec<(u64, String)> = Vec::new();
    for p in points {
        if !kept.contains(&p) {
            kept.push(p);
        }
    }
    kept
}

/// What the dialog says so far: the sketch, the ground's points, the links and the guide lines.
struct Said {
    sketch: u64,
    /// The ground, then each link.
    groups: Vec<Vec<String>>,
    links: Vec<LinkDraft>,
    lines: Vec<String>,
}

fn said(f: &LayoutForm, inputs: &[SelInput]) -> Result<Said, String> {
    let [ground, next, lines] = [(0, true), (1, true), (2, false)].map(|(k, ends)| picked(inputs, k, ends));
    let sketch = f.sketch.or_else(|| next.iter().chain(&ground).chain(&lines).map(|(sketch, _)| *sketch).next());
    let sketch = sketch.ok_or_else(|| tr!("linkage.need_points").to_string())?;
    if ground.iter().chain(&next).chain(&lines).any(|(of, _)| *of != sketch) {
        return Err(tr!("linkage.one_sketch").to_string());
    }
    let ids = |list: Vec<(u64, String)>| list.into_iter().map(|(_, id)| id).collect::<Vec<_>>();
    let mut links = f.links.clone();
    if !next.is_empty() {
        links.push(LinkDraft { points: ids(next), ..f.next.clone() });
    }
    let groups = std::iter::once(ids(ground)).chain(links.iter().map(|l| l.points.clone())).collect();
    Ok(Said { sketch, groups, links, lines: ids(lines) })
}

/// `linkage.layout`'s parameters.
pub fn layout_params(s: &Session, f: &LayoutForm, inputs: &[SelInput]) -> Result<Value, String> {
    let said = said(f, inputs)?;
    let short = || tr!("linkage.need_points").to_string();
    if said.links.is_empty() || said.links.iter().any(|l| l.points.len() < 2) {
        return Err(short());
    }
    let names: Vec<String> = said.links.iter().enumerate().map(|(k, l)| l.name(k)).collect();
    let links: Vec<Value> = said
        .links
        .iter()
        .zip(&names)
        .map(|(l, name)| {
            let mut link = json!({"name": name, "points": l.points});
            if !l.length.trim().is_empty() {
                link["length"] = json!(crate::length_input::expression(&s.doc, &l.length, expr::Kind::Length));
            }
            link
        })
        .collect();
    let places = meeting_points(s, said.sketch, &said.groups);
    let pins: Vec<&String> = places.iter().map(|(id, _)| id).filter(|id| f.pins.contains(id)).collect();
    let mut guides = Vec::new();
    for line in &said.lines {
        let (slides, on) = f.guides.get(line).copied().unwrap_or_default();
        let on_line = points_on_guide(s, said.sketch, line, &said.groups);
        let (point, link) = on_line.get(slides).or(on_line.first()).ok_or_else(|| tr!("linkage.nothing_slides", line = line))?;
        let name = |group: usize| group.checked_sub(1).and_then(|k| names.get(k)).map_or("ground", String::as_str);
        guides.push(json!({"line": line, "point": point, "link": name(*link), "on": name(on)}));
    }
    Ok(json!({"sketch": said.sketch, "ground": said.groups.first(), "links": links, "pins": pins, "guides": guides}))
}

pub fn layout_rows(app: &SolveApp, host: &mut impl ToolBody, f: &mut LayoutForm, inputs: &mut [SelInput], active: &mut usize) -> bool {
    // The count stays while the next one is worked out, so the rows above do not move under the
    // pointer. The places left apart are the ones not ticked.
    if app.preview.error.is_some() || said(f, inputs).is_ok_and(|said| said.links.is_empty()) {
        f.inputs = None;
    } else if let Some((r, count)) = app.preview.placed.as_ref().and_then(|r| Some((r, r["inputs"].as_u64()?))) {
        let by: Vec<&str> = r["drive"].as_array().into_iter().flatten().filter_map(|d| d["name"].as_str()).collect();
        let all_driven = count > 0 && usize::try_from(count).is_ok_and(|n| n == by.len());
        let count = count.to_string();
        f.inputs = Some(if all_driven { tr!("linkage.inputs_by", count = &count, joints = &by.join(", ")) } else { count });
    }
    layout_fields(&app.session, host, f, inputs, active)
}

/// The dialog's rows, from the design and the draft alone.
fn layout_fields(s: &Session, host: &mut impl ToolBody, f: &mut LayoutForm, inputs: &mut [SelInput], active: &mut usize) -> bool {
    let ready = picked(inputs, 1, true).len() >= 2;
    let next = f.links.len();
    let name = f.next.name(next);
    let mut add = false;
    let mut enter = host.show([
        Field::text("link_name", "Name", &mut f.next.name, &name),
        Field::expr("link_length", "Length", &mut f.next.length, "").with_help(tr!("linkage.length_tip")),
        Field::action("link_add", tr!("linkage.add"), ready, &mut add).with_help(tr!("linkage.add_tip")),
    ]);
    if add && let Ok(said) = said(f, inputs) {
        f.sketch = Some(said.sketch);
        f.links = said.links;
        f.next = LinkDraft::default();
        if let Some(input) = inputs.get_mut(1) {
            input.items.clear();
        }
        *active = 1;
        host.request_repaint();
    }
    let mut gone = None;
    for (k, link) in f.links.iter_mut().enumerate() {
        let (label, points, mut delete) = (link.name(k), link.points.join(", "), false);
        let [group, name, length, on] = ["link", "link_name", "link_length", "link_points"].map(|id| format!("{id}_{k}"));
        let fields = vec![
            Field::text(&name, "Name", &mut link.name, &label),
            Field::expr(&length, "Length", &mut link.length, "").with_help(tr!("linkage.length_tip")),
            Field::value(&on, "Points", &points),
        ];
        let target = format!("dialog:button:{label}:Delete");
        let card = CardDelete { tooltip: tr!("linkage.remove"), target: &target, clicked: &mut delete };
        enter |= host.show([Field::removable_group(&group, &label, fields, card)]);
        if delete {
            gone = Some(k);
        }
    }
    if let Some(k) = gone {
        f.links.remove(k);
        // The links after it are one less; which one carries a line is asked again.
        f.guides.clear();
        if f.links.is_empty() {
            f.sketch = None;
        }
        host.request_repaint();
    }

    let Ok(said) = said(f, inputs) else { return enter };
    let ground = tr!("linkage.the_ground");
    let named = |k: &usize| k.checked_sub(1).and_then(|k| Some(said.links.get(k)?.name(k))).unwrap_or_else(|| ground.to_string());
    let places = meeting_points(s, said.sketch, &said.groups);
    host.show([Field::hint("linkage_pins", if places.is_empty() { tr!("linkage.no_meeting") } else { tr!("linkage.pins") })]);
    for (k, (id, there)) in places.iter().enumerate() {
        let mut on = f.pins.contains(id);
        let label = there.iter().map(named).collect::<Vec<_>>().join(" + ");
        host.show([Field::toggle(&format!("pin_{k}"), &label, &mut on).with_help(id)]);
        f.pins.retain(|p| p != id);
        if on {
            f.pins.push(id.clone());
        }
    }
    for (k, line) in said.lines.iter().enumerate() {
        let (slides, on) = f.guides.entry(line.clone()).or_default();
        let on_line = points_on_guide(s, said.sketch, line, &said.groups);
        if on_line.is_empty() {
            host.show([Field::warning(&format!("guide_none_{k}"), &tr!("linkage.nothing_slides", line = line))]);
            continue;
        }
        *slides = (*slides).min(on_line.len() - 1);
        let on_line: Vec<String> = on_line.iter().map(|(point, link)| format!("{} ({point})", named(link))).collect();
        let on_line: Vec<&str> = on_line.iter().map(String::as_str).collect();
        let carriers: Vec<String> = (0..said.groups.len()).map(|k| named(&k)).collect();
        let carriers: Vec<&str> = carriers.iter().map(String::as_str).collect();
        *on = (*on).min(carriers.len().saturating_sub(1));
        host.show([
            Field::choice(&format!("guide_slides_{k}"), &tr!("linkage.slides", line = line), slides, &on_line),
            Field::choice(&format!("guide_on_{k}"), tr!("linkage.carried_by"), on, &carriers),
        ]);
    }

    if let Some(inputs) = &f.inputs {
        host.show([Field::value("linkage_inputs", tr!("linkage.inputs"), inputs)]);
    }
    host.show([Field::hint("linkage_note", tr!("linkage.layout_note"))]);
    enter
}

// ---- Fit Part to Link ----

#[derive(Clone, Debug)]
pub struct FitForm {
    /// The link to replace, by occurrence.
    pub link: Option<u64>,
    swap: bool,
    copy: bool,
    accept_length: bool,
    /// For each frame, its axis the other way.
    reverse: Vec<bool>,
    /// What is compared: 0 nothing, then each kept trace, then a picked point (`motion`).
    pub compare: usize,
    pub motion: TraceForm,
    /// How the picks fit, for the parameters (and design) it was read for.
    report: Option<(String, Result<FitReport, String>)>,
    /// The comparison shown and the last one started, as Motion Trace keeps them.
    pub shown: Option<(String, Result<Value, String>)>,
    tracing: Option<Arc<Tracing>>,
    /// The sample the parts are shown at, 0 for where they are.
    pub at: u32,
    pub hover: Hover,
}

/// The occurrences a part can take the place of: held by two joints or more, a layout's links
/// (references, counted in no bill of materials) first.
fn links(s: &Session) -> Vec<(u64, String)> {
    let mut held: Vec<(bool, u64, String)> = s
        .doc
        .active_occurrences()
        .filter(|o| {
            let on = |j: &&solidcraft_engine::doc::joints::Joint| (j.a.occurrence == o.id) != (j.b.occurrence == o.id);
            s.doc.assembly.joints.iter().filter(on).count() >= 2
        })
        .map(|o| (o.bom_type != Some(BomType::Reference), o.id, o.name.clone()))
        .collect();
    held.sort_by_key(|(part, ..)| *part);
    held.into_iter().map(|(_, id, name)| (id, name)).collect()
}

pub fn fit_start(s: &Session, joint: usize) -> (FitForm, Vec<SelInput>) {
    let selected = s.selection.iter().find_map(|sel| match sel {
        Sel::Occurrence { path } => path.last().copied(),
        Sel::ExternalSketchCurve { sketch, .. } | Sel::SketchCurve { sketch: Some(sketch), .. } => {
            s.doc.feature(*sketch).and_then(|f| s.doc.occurrence_of(f.component)).map(|o| o.id)
        }
        Sel::SketchPoint { id } => {
            let sketch = id.split_once(':')?.0.parse().ok()?;
            s.doc.feature(sketch).and_then(|f| s.doc.occurrence_of(f.component)).map(|o| o.id)
        }
        _ => None,
    });
    let list = links(s);
    // The one selected, else the one whose point a kept trace follows: its path is compared.
    let traced = s.doc.assembly.traces.iter().filter_map(|t| t.occurrence.last().copied());
    let link = selected.into_iter().chain(traced).find(|id| list.iter().any(|(l, _)| l == id)).or(list.first().map(|(id, _)| *id));
    let form = FitForm {
        link,
        swap: false,
        copy: false,
        accept_length: false,
        reverse: Vec::new(),
        // A kept trace of the design is compared unasked: it is there to be looked at.
        compare: usize::from(!s.doc.assembly.traces.is_empty()),
        motion: trace::form(s, joint),
        report: None,
        shown: None,
        tracing: None,
        at: 0,
        hover: None,
    };
    (form, vec![SelInput::new("linkage.frames", SNAPS, true), SelInput::new(MARKER, SNAPS, false)])
}

/// The parameters `linkage.fit_part` and `linkage.compare` share.
fn keys(app: &SolveApp, f: &FitForm, inputs: &[SelInput]) -> Result<Value, String> {
    let link = f.link.ok_or_else(|| tr!("linkage.no_link").to_string())?;
    let pins = link_pins(&app.session, link).len();
    let input = inputs.first().ok_or("no input")?;
    let frames: Vec<Value> = input.items.iter().filter_map(|sel| snap_in(app, input, sel)).map(|snap| snap.param).collect();
    if frames.len() != pins {
        return Err(tr!("linkage.need_frames", count = &pins.to_string()));
    }
    let mut p = json!({"link": link, "frames": frames});
    for (key, on) in [("swap", f.swap), ("copy", f.copy), ("accept_length", f.accept_length)] {
        if on {
            p[key] = json!(true);
        }
    }
    if f.reverse.iter().any(|r| *r) {
        p["reverse"] = json!(f.reverse.iter().take(pins).collect::<Vec<_>>());
    }
    Ok(p)
}

/// What a fit report was read for: the design and the parameters.
fn report_key(app: &SolveApp, p: &Result<Value, String>) -> String {
    format!("{:?}:{}:{p:?}", app.session.design_token(), app.session.model_revision())
}

/// `linkage.fit_part`'s parameters, or what is left to pick or decide: a part that lies the other
/// way round or has its pins another distance apart waits for the user's answer.
pub fn fit_params(app: &SolveApp, f: &FitForm, inputs: &[SelInput]) -> Result<Value, String> {
    let p = keys(app, f, inputs);
    let read = f.report.as_ref().filter(|(k, _)| *k == report_key(app, &p));
    let p = p?;
    let fits = match read {
        Some((_, r)) => r.as_ref().map(|r| r.fits).map_err(String::clone),
        None => fit_report(&app.session, &p).map(|r| r.fits).map_err(|e| e.to_string()),
    }?;
    if fits || f.accept_length { Ok(p) } else { Err(tr!("linkage.other_length").to_string()) }
}

/// Whether a refusal says what is left to pick or decide in one of these windows: it comes from
/// the window itself, not from a failure of the design.
pub fn undecided(app: &SolveApp, d: &Dialog, error: &str) -> bool {
    let said = match &d.kind {
        Kind::Assembly(Asm::LinkageLayout(f)) => layout_params(&app.session, f, &d.inputs),
        Kind::Assembly(Asm::FitPart(f)) => fit_params(app, f, &d.inputs),
        _ => return false,
    };
    said.is_err_and(|e| e == error)
}

/// `linkage.compare`'s, or `None` with nothing to compare.
fn compare_params(app: &SolveApp, f: &FitForm, inputs: &[SelInput]) -> Option<Result<Value, String>> {
    let traces = &app.session.doc.assembly.traces;
    let k = f.compare.checked_sub(1)?;
    let motion = match traces.get(k) {
        Some(t) => Ok(json!({"trace": t.sketch})),
        None => trace::params(&app.session, &f.motion, inputs.get(1..).unwrap_or_default()).map(trace::preview_params),
    };
    Some(motion.and_then(|motion| {
        let mut p = keys(app, f, inputs)?;
        if let (Some(p), Value::Object(motion)) = (p.as_object_mut(), motion) {
            p.extend(motion);
        }
        Ok(p)
    }))
}

/// The preview at the sample asked for: the drive's value there, after the part is in place.
pub fn animate(f: &FitForm, cmds: &mut Vec<(String, Value)>) {
    let Some((_, Ok(r))) = &f.shown else { return };
    let sample = f.at.checked_sub(1).and_then(|k| r["input"]["values"].get(k as usize));
    if let (Some(v), false) = (sample, cmds.is_empty()) {
        // One that cannot be reached stops short, as it does in the comparison.
        let drive = json!({"joint": r["input"]["joint"], "index": r["input"]["index"], "value": v});
        cmds.push(("joint.drive".into(), drive));
    }
}

/// The link and how the part goes on it; `false` with no link in the design to replace.
fn link_rows(s: &Session, host: &mut impl ToolBody, f: &mut FitForm) -> bool {
    let list = links(s);
    let Some(mut at) = list.iter().position(|(id, _)| Some(*id) == f.link).or((!list.is_empty()).then_some(0)) else {
        host.show([Field::hint("linkage_none", tr!("linkage.no_link"))]);
        return false;
    };
    let names: Vec<&str> = list.iter().map(|(_, name)| name.as_str()).collect();
    host.show([Field::choice("linkage_link", tr!("linkage.link"), &mut at, &names)]);
    let link = list.get(at).map(|(id, _)| *id);
    if link != f.link {
        (f.link, f.at) = (link, 0);
        f.reverse.clear();
        host.request_repaint();
    }
    let pins = link.map(|link| link_pins(s, link)).unwrap_or_default();
    f.reverse.resize(pins.len(), false);
    let mut order: Vec<&str> = pins.iter().map(|(_, name, _)| name.as_str()).collect();
    if f.swap {
        order.reverse();
    }
    host.show([
        Field::value("linkage_order", tr!("linkage.order"), &order.join(", ")),
        Field::toggle("linkage_swap", tr!("linkage.swap"), &mut f.swap),
        Field::toggle("linkage_copy", tr!("linkage.copy"), &mut f.copy).with_help(tr!("linkage.copy_tip")),
    ]);
    for (k, ((_, name, _), turned)) in pins.iter().zip(&mut f.reverse).enumerate() {
        host.show([Field::toggle(&format!("linkage_reverse_{k}"), &tr!("linkage.reverse", joint = name), turned)]);
    }
    true
}

/// The pins' spacings, and the question whether a part `off` by so much is fitted all the same.
fn spacing_rows(host: &mut impl ToolBody, spacing: &str, off: Option<&str>, accept: &mut bool) {
    host.show([Field::value("linkage_spacing", tr!("linkage.spacing"), spacing)]);
    if let Some(off) = off {
        host.show([
            Field::warning("linkage_off", &tr!("linkage.off", off = off)),
            Field::toggle("linkage_accept", tr!("linkage.accept_length"), accept),
        ]);
    }
}

/// What is compared, and the motion of a picked point.
fn motion_rows(s: &Session, host: &mut impl ToolBody, f: &mut FitForm) -> bool {
    let sketch_name = |id: u64| s.doc.feature(id).map_or_else(|| id.to_string(), |f| f.name.clone());
    let traces: Vec<String> = s.doc.assembly.traces.iter().map(|t| sketch_name(t.sketch)).collect();
    let mut options = vec![solidcraft_ui_text::tr_label("None")];
    options.extend(traces.iter().map(String::as_str));
    options.push(tr!("linkage.picked_point"));
    f.compare = f.compare.min(options.len() - 1);
    let picked_point = f.compare + 1 == options.len();
    host.show([Field::choice("linkage_compare", tr!("linkage.compare"), &mut f.compare, &options)]);
    if picked_point {
        return trace::motion_rows(s, host, &mut f.motion);
    }
    host.hide_picks(&[MARKER]);
    false
}

/// The sample the parts are shown at.
fn sample_row(host: &mut impl ToolBody, at: &mut u32, samples: u32) {
    let row = Field::numeric("linkage_at", Numeric::Unsigned(tr!("linkage.show_at"), at, 0..=samples, 1.0, ""));
    host.show([row.with_help(tr!("linkage.show_at_tip"))]);
}

pub fn fit_rows(app: &mut SolveApp, host: &mut impl ToolBody, f: &mut FitForm, inputs: &[SelInput]) -> bool {
    if !link_rows(&app.session, host, f) {
        return false;
    }

    // How the picks fit, read again when they or the design change.
    let design = format!("{:?}:{}:", app.session.design_token(), app.session.model_revision());
    let p = keys(app, f, inputs);
    let picked = p.is_ok();
    let key = report_key(app, &p);
    if f.report.as_ref().is_none_or(|(k, _)| *k != key) {
        let r = p.and_then(|p| fit_report(&app.session, &p).map_err(|e| e.to_string()));
        f.report = Some((key, r));
    }
    if let Some((_, Err(e))) = f.report.as_ref().filter(|_| picked) {
        host.show([Field::warning("linkage_refused", &shown_error(e))]);
    }
    if let Some((_, Ok(r))) = &f.report {
        let mm = |v: f64| crate::length_input::shown(&app.session.doc, v);
        let spacing = tr!("linkage.spacing_values", link = &mm(r.link_spacing_mm), part = &mm(r.part_spacing_mm));
        let off = (!r.fits).then(|| mm(r.pins.iter().map(|p| p.off_mm).fold(0.0, f64::max)));
        spacing_rows(host, &spacing, off.as_deref(), &mut f.accept_length);
    }
    compare_rows(app, host, f, inputs, &design)
}

fn compare_rows(app: &mut SolveApp, host: &mut impl ToolBody, f: &mut FitForm, inputs: &[SelInput], design: &str) -> bool {
    let enter = motion_rows(&app.session, host, f);
    let Some(p) = compare_params(app, f, inputs) else {
        (f.shown, f.tracing, f.at) = (None, None, 0);
        return enter;
    };
    let key = format!("{design}{p:?}");
    f.shown.take_if(|(k, _)| !k.starts_with(design));
    // What is still to pick is said once, by the dialog's own line.
    if p.is_err() {
        f.shown = None;
        return enter;
    }
    trace::update(app, (&mut f.shown, &mut f.tracing), "linkage.compare", p, &key);
    if f.shown.as_ref().is_none_or(|(k, _)| *k != key) {
        host.request_frame_after(POLL);
    }
    let r = match &f.shown {
        Some((_, Ok(r))) => r,
        Some((_, Err(e))) => {
            host.show([Field::error_status("linkage_compare_error", &shown_error(e))]);
            return enter;
        }
        None => return enter,
    };
    let joint = r["input"]["name"].as_str().unwrap_or_default();
    let degrees = r["input"]["unit"] == "deg";
    let shown = |v: &Value, degrees: bool| {
        let v = v.as_f64().unwrap_or(0.0);
        if degrees { format!("{v:.1}°") } else { crate::prefs::show_mm(app, v, 1) }
    };
    if let (Some(off), Some(k)) = (r["max_displacement_mm"].as_f64(), r["max_at"].as_u64()) {
        let at = r["input"]["values"].get(k as usize).map(|v| shown(v, degrees)).unwrap_or_default();
        let off_mm = crate::prefs::show_mm(app, off, 1);
        // Paths that agree have no place where they differ most.
        let text = if off < 1e-6 { off_mm } else { tr!("linkage.max_at", off = &off_mm, joint = joint, value = &at) };
        host.show([Field::value("linkage_max", tr!("linkage.max"), &text)]);
    }
    for (which, who) in [("before", tr!("linkage.with_link")), ("after", tr!("linkage.with_part"))] {
        let dead = &r[which]["dead_point"]["input"];
        if dead.is_number() {
            let text = tr!("linkage.dead_point", who = who, driven = joint, input = &shown(dead, degrees));
            host.show([Field::warning(&format!("linkage_dead_{which}"), &text)]);
        }
        let stop = &r[which]["stop"];
        if stop.is_null() {
            continue;
        }
        let input = shown(&stop["input"], degrees);
        let named = stop["joint"].as_str().unwrap_or_default();
        let text = match stop["why"].as_str() {
            Some("limit") => tr!("linkage.stop_limit", who = who, joint = named, driven = joint, input = &input),
            Some("contact") => {
                let [a, b] = [0, 1].map(|k| stop["parts"].get(k).and_then(Value::as_str).unwrap_or_default());
                tr!("linkage.stop_contact", who = who, a = a, b = b, driven = joint, input = &input)
            }
            _ => tr!("linkage.stop_loop", who = who, joint = named, driven = joint, input = &input),
        };
        let pose = stop["pose"].as_array().into_iter().flatten();
        let pose: Vec<String> =
            pose.map(|v| format!("{} {}", v["name"].as_str().unwrap_or_default(), shown(&v["value"], v["unit"] == "deg"))).collect();
        host.show([
            Field::warning(&format!("linkage_stop_{which}"), &text),
            Field::value(&format!("linkage_pose_{which}"), tr!("linkage.pose"), &pose.join(", ")),
        ]);
    }
    if r["before"]["dead_points_checked"] == false || r["after"]["dead_points_checked"] == false {
        host.show([Field::hint("linkage_dead_unchecked", tr!("linkage.dead_unchecked"))]);
    }
    let samples = r["input"]["values"].as_array().map_or(0, Vec::len);
    let samples = u32::try_from(samples).unwrap_or(0);
    f.at = f.at.min(samples);
    let mut show = f.at;
    sample_row(host, &mut show, samples);
    host.show([Field::hint("linkage_compare_note", tr!("linkage.compare_note"))]);
    if show != f.at {
        f.at = show;
        host.request_repaint();
    }
    enter
}

/// The link's pins and the picked frames with their axes, the two paths, and where each stops.
pub fn overlay(app: &SolveApp, painter: &egui::Painter, proj: &Proj, f: &FitForm, inputs: &[SelInput]) {
    let (t, half) = (Tokens::get(), app.cam.half_height());
    let pins = f.link.map(|link| link_pins(&app.session, link)).unwrap_or_default();
    let mut spots = Vec::new();
    for (_, name, [_, _, [zx, zy, zz, _], [x, y, z, _]]) in &pins {
        let at = Vec3::new(*x, *y, *z);
        spots.push(at);
        glyph(painter, proj, &SnapPt { at, z: Vec3::new(*zx, *zy, *zz), kind: SnapKind::Vertex, param: Value::Null }, t.accent, half, Some(name));
    }
    let spacing = |ends: &[Vec3], mm: f64, colour| {
        let &[a, b, ..] = ends else { return };
        if let (Some(a), Some(b)) = (proj.to_screen(a), proj.to_screen(b)) {
            painter.line_segment([a, b], Stroke::new(1.5, colour));
            crate::canvas::note_at(painter, a + (b - a) * 0.5, &crate::length_input::shown(&app.session.doc, mm));
        }
    };
    let report = f.report.as_ref().and_then(|(_, r)| r.as_ref().ok());
    if let Some(r) = report {
        spacing(&spots, r.link_spacing_mm, t.accent);
    }
    let mut picked = Vec::new();
    if let Some(input) = inputs.first() {
        for (k, sel) in input.items.iter().enumerate() {
            if let Some(snap) = snap_in(app, input, sel).map(|snap| placed_snap(app, sel, snap)) {
                picked.push(snap.at);
                glyph(painter, proj, &snap, t.warning, half, Some(&(k + 1).to_string()));
            }
        }
    }
    if let Some(r) = report.filter(|_| !app.preview.active) {
        spacing(&picked, r.part_spacing_mm, t.warning);
    }
    let Some((_, Ok(r))) = &f.shown else { return };
    let xyz = |p: &Value| p.as_array().and_then(|a| Some(Vec3::new(a.first()?.as_f64()?, a.get(1)?.as_f64()?, a.get(2)?.as_f64()?)));
    let at_sample = f.at.checked_sub(1).map(|k| k as usize);
    let mut there = Vec::new();
    for (which, colour) in [("before", t.accent), ("after", t.warning)] {
        let on_screen = |p: &Value| proj.to_screen(xyz(p)?);
        let path = r[which]["points"].as_array();
        let points: Vec<Pos2> = path.into_iter().flatten().filter_map(on_screen).collect();
        if let Some(first) = points.first() {
            painter.circle_filled(*first, 3.5, colour);
        }
        if let Some(last) = points.last().filter(|_| !r[which]["stop"].is_null()) {
            for d in [egui::vec2(5.0, 5.0), egui::vec2(5.0, -5.0)] {
                painter.line_segment([*last - d, *last + d], Stroke::new(2.0, t.error));
            }
        }
        there.extend(at_sample.and_then(|k| path?.get(k)).and_then(on_screen).map(|p| (p, colour)));
        painter.add(egui::Shape::line(points, Stroke::new(2.0, colour)));
    }
    for (p, colour) in &there {
        painter.circle(*p, 4.5, *colour, Stroke::new(1.5, t.icons.marker_halo));
    }
}
