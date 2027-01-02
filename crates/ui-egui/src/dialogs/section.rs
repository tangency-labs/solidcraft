//! Section Analysis builds one temporary frame from the same exact geometry as Construct.
//! The picker, hover ghost and command all ask the same resolver. No construction features
//! or names are made by an inspection.
pub(super) mod follow;

use super::tool_body::{ToolBody, render};
use super::{Dialog, Hit, Kind, Sel, Session, SolveApp, Vec3, section_cut, section_shown, sels};
use crate::selection::{self, SelInput};
use crate::tool_form::Field;
use cad_values::{Plane, Vec2};
use serde_json::json;
use solidcraft_engine::{
    doc::{construct, expr::Kind as ValueKind},
    geom::prelude::*,
};

#[derive(Clone, Debug, Default)]
pub struct Placement {
    follow: Option<follow::Binding>,
    frame: Option<Plane>,
    reattach: bool,
    keep_world: bool,
    pub(crate) normal: bool,
    /// Next point pick: add a reference, locate the pivot, or translate the cut.
    pub(crate) target: usize,
    /// Remember the last fully defined frame while replacing one reference.
    last: Option<Plane>,
    /// Text stays as typed until a point or handle moves the centre.
    xy: Option<[String; 2]>,
    replace: Option<usize>,
    /// A viewport Shift-click, consumed by the dialog's Apply path.
    pub(super) next: Option<Sel>,
    /// Shift is held, so the view offers supports for the next cut whichever field is active
    /// ([`offer_next`]).
    offers_next: bool,
    /// The plane already turned to the view ([`face_view`]): each is turned once.
    pub(super) faced: Option<Plane>,
    /// Point labels live only as long as their picks in this inspection.
    point_types: Vec<(Sel, &'static str)>,
}

impl Placement {
    /// Follow reference, or the pivot's Pick choice, asked for the next pick itself.
    pub(crate) fn waits_for_pick(&self) -> bool {
        self.reattach || self.target != 0
    }

    pub(super) fn coordinates(&self, s: &Session) -> Result<Option<Vec2>, String> {
        let Some([x, y]) = &self.xy else { return Ok(None) };
        let read = |v: &str| crate::length_input::eval(&s.doc, v, ValueKind::Length).map_err(|e| e.to_string());
        Ok(Some(Vec2::new(read(x)?, read(y)?)))
    }

    pub(super) fn for_edit(&self) -> Box<Self> {
        Box::new(Self { follow: self.follow.clone(), normal: self.normal, last: self.last, point_types: self.point_types.clone(), ..Self::default() })
    }
}

/// The Distance as `inspect.section` reads it: a bare number in the design's unit, in a formula too.
fn depth(s: &Session, offset: &str) -> Option<f64> {
    let e = crate::length_input::expression(&s.doc, offset, ValueKind::Length);
    solidcraft_engine::doc::Document::eval_as_features(&s.doc.evaluation_values(), &e, ValueKind::Length).ok()
}

/// A changed or deleted reference must not silently shift an existing section on Edit.
pub(super) fn still_matches(s: &Session, d: &Dialog, saved: solidcraft_engine::SectionPlane) -> bool {
    let Kind::Section { offset, flip, slice, .. } = &d.kind else { return false };
    let Ok((cut, _)) = section_cut(s, d) else { return false };
    let Some(depth) = depth(s, offset) else { return false };
    let normal = if *flip && !*slice { -cut.normal() } else { cut.normal() };
    super::same_cut((cut.offset(-depth).origin, normal), (saved.origin, saved.normal))
}

pub(super) fn input() -> SelInput {
    SelInput::new("Plane", super::auto::PICKS | selection::SNAP_POINTS | selection::EXTERNAL_POINTS | selection::SKETCH_LINES, false)
        .tip("section.refs_tip")
}

/// The dialog is on the saved section `name`. Its id is kept too: it stays that section when it is
/// renamed while the dialog is open.
pub(crate) fn open_saved(s: &Session, d: &mut Dialog, name: &str) {
    forget_saved(d);
    let saved = s.doc.saved_sections.iter().find(|x| x.name == name);
    d.extra.insert("saved".into(), json!(name));
    d.extra.insert("saved_id".into(), json!(saved.map_or(0, |x| x.id)));
    if let Some(saved) = saved.filter(|x| x.id == 0) {
        d.extra.insert("saved_as".into(), json!(saved.planes));
        let twins = json!(twins(s, d, name));
        d.extra.insert("saved_twins".into(), twins);
    }
}

/// The names of the saved sections without an id that are as the dialog's own was when it opened, without
/// the one named `but`.
fn twins<'a>(s: &'a Session, d: &Dialog, but: &str) -> Vec<&'a str> {
    let same = |x: &&solidcraft_engine::doc::SavedSection| x.id == 0 && x.name != but && d.extra.get("saved_as") == Some(&json!(x.planes));
    s.doc.saved_sections.iter().filter(same).map(|x| x.name.as_str()).collect()
}

/// Save keeps the section the dialog was opened on, and only as it was opened: with the plane it edits, or
/// the same box, still in it. Undo, or saving the section again, can have put other planes in its place, and
/// one of an older design, which has no id, can't be told from another like it that got a new name since.
/// Save then says so and changes nothing (#46082).
pub(super) fn still_opened(s: &Session, d: &Dialog) -> Result<(), String> {
    use serde_json::Value;
    let Some(saved) = saved_now(s, d) else { return Ok(()) };
    let boxed = d.extra.get("saved_box").and_then(Value::as_array);
    let mut kept = ["edited_plane", "saved_plane"].into_iter().filter_map(|key| d.extra.get(key)).chain(boxed.into_iter().flatten());
    let before: Vec<&str> = d.extra.get("saved_twins").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect();
    let known = saved.id != 0 || twins(s, d, &saved.name).iter().all(|name| before.contains(name));
    if known && boxed.is_none_or(|planes| planes.len() == saved.planes.len()) && kept.all(|plane| plane_now(saved, plane).is_some()) {
        return Ok(());
    }
    Err(tr!("section.saved_changed", name = &saved.name))
}

/// The saved section the dialog is on was renamed to `name` in its list. One of an older design has no
/// id to find it by, so the dialog keeps its earlier names too: Undo brings them back.
pub(crate) fn renamed_without_id(s: &Session, d: &mut Dialog, name: &str) {
    let mut before = d.extra.remove("saved_before").and_then(|x| x.as_array().cloned()).unwrap_or_default();
    before.extend(d.extra.get("saved").cloned());
    let plane = ["saved_plane", "edited_plane", "saved_box"].map(|key| d.extra.remove_entry(key));
    open_saved(s, d, name);
    d.extra.extend(plane.into_iter().flatten());
    d.extra.insert("saved_before".into(), json!(before));
}

/// The saved section `name` was picked in the dialog's list: Save keeps that one from here on, not the
/// one the dialog was opened on (#46082).
pub(super) fn picked_saved(s: &Session, d: &mut Dialog, name: &str) {
    open_saved(s, d, name);
}

fn forget_saved(d: &mut Dialog) {
    for key in ["saved", "saved_id", "saved_as", "saved_twins", "saved_before", "saved_plane", "edited_plane", "saved_box"] {
        d.extra.remove(key);
    }
}

/// The saved section the dialog was opened on, as the design has it now. `None` where it is gone: Save
/// then makes a new one. Whether it still is what was opened, [`still_opened`] says.
pub(super) fn saved_now<'a>(s: &'a Session, d: &Dialog) -> Option<&'a solidcraft_engine::doc::SavedSection> {
    use serde_json::Value;
    use solidcraft_engine::doc::SavedSection;
    let name = d.extra.get("saved").and_then(Value::as_str)?;
    let sections = &s.doc.saved_sections;
    match d.extra.get("saved_id").and_then(Value::as_u64).filter(|id| *id != 0) {
        Some(id) => sections.iter().find(|x| x.id == id),
        // A section of an older design has no id. It goes by its planes and its name: the last one it
        // had here that the design has now. Another section can have got that name since.
        None => {
            let before = d.extra.get("saved_before").and_then(Value::as_array).into_iter().flatten().rev().filter_map(Value::as_str);
            let same = |x: &&SavedSection| x.id == 0 && d.extra.get("saved_as") == Some(&json!(x.planes));
            std::iter::once(name).chain(before).find_map(|name| sections.iter().filter(same).find(|x| x.name == name))
        }
    }
}

/// The number that `kept`, a plane of the saved section as the dialog was opened on it, has in the section
/// now. Saving the section again gives its planes new numbers and Undo the old ones, so it is known by what
/// it cuts, or by what it follows, which a changed design moves, to a rounding: the Section card works a
/// plane out again when only its hatch changes. `None` where the section has it no more.
fn plane_now(saved: &solidcraft_engine::doc::SavedSection, kept: &serde_json::Value) -> Option<u64> {
    use solidcraft_engine::doc::SavedSectionPlane;
    let kept: SavedSectionPlane = serde_json::from_value(kept.clone()).ok()?;
    let same_cut = cad_geom::plane_geom::same_half_space;
    let same = |p: &&SavedSectionPlane| {
        p.slice == kept.slice
            && match (&p.attachment, &kept.attachment) {
                (None, None) => same_cut((p.origin, p.normal), (kept.origin, kept.normal)),
                (Some(a), Some(b)) => {
                    let local = |a: &solidcraft_engine::doc::saved_sections::SectionAttachment| (a.local.origin, a.local.normal());
                    a.support == b.support && a.offset == b.offset && a.flip == b.flip && same_cut(local(a), local(b))
                }
                _ => false,
            }
    };
    let planes = || saved.planes.iter().filter(same);
    planes().find(|p| p.id == kept.id).or_else(|| planes().next()).map(|p| p.id)
}

pub(super) fn on_show(s: &Session, id: u64) -> bool {
    s.section.iter().chain(&s.section_hidden).any(|c| c.id == id)
}

/// The plane Save moves, of the one the dialog edits: none where that left with its saved section
/// (#46082). Undo can bring both back, so the dialog keeps them. A plane only taken off show is still
/// the one meant, and the command says that it isn't there. Taken off show and shown again, it can have
/// another number: then that one is meant.
fn edited(app: &SolveApp, d: &Dialog, edit: Option<u64>) -> Option<u64> {
    let s = &app.session;
    let edit = edit.filter(|id| on_show(s, *id) || !d.extra.contains_key("saved") || saved_now(s, d).is_some())?;
    let now = d.extra.get("edited_plane").zip(saved_now(s, d)).and_then(|(kept, saved)| {
        let own = plane_now(saved, kept)?;
        let shown = s.section.iter().chain(&s.section_hidden).map(|c| c.id);
        std::iter::once(edit).chain(shown).find(|id| super::saved_plane_of(app, &saved.name, *id) == Some(own))
    });
    Some(now.unwrap_or(edit))
}

/// What Save does with the dialog's plane.
pub(super) struct Target {
    /// The plane on show that it moves; none where it adds one.
    pub replace: Option<u64>,
    /// The plane of the saved section it is kept in place of, where that section has others.
    pub over: Option<u64>,
    /// It becomes a saved section of its own, though the dialog is on one: another cut took the number of
    /// the plane edited, and the saved section would lose planes (#46082).
    pub apart: bool,
}

pub(super) fn target(app: &SolveApp, d: &Dialog, edit: Option<u64>) -> Target {
    let s = &app.session;
    let replace = edited(app, d, edit);
    let saved = saved_now(s, d);
    let over = match replace {
        Some(id) => saved.and_then(|saved| super::saved_plane_of(app, &saved.name, id)),
        None => saved.zip(d.extra.get("saved_plane")).and_then(|(saved, kept)| plane_now(saved, kept)),
    };
    let kept = d.extra.get("edited_plane").filter(|_| replace.is_some());
    let other = over.is_none() || saved.zip(kept).is_some_and(|(saved, kept)| over != plane_now(saved, kept));
    if other && would_drop_planes(s, d, replace) {
        return Target { replace: None, over: None, apart: true };
    }
    Target { replace, over, apart: false }
}

/// Whether saving the plane `edit` of the section on show (none: a new one), which is none of the saved
/// section's own, would put it in place of that section's several planes (#46082). A box is saved as a
/// plane on purpose. A plane that is not on show is left to the command, which says so.
fn would_drop_planes(s: &Session, d: &Dialog, edit: Option<u64>) -> bool {
    edit.is_none_or(|id| on_show(s, id))
        && saved_now(s, d).is_some_and(|saved| saved.planes.len() > 1 && super::section_box::of_saved(&saved.planes).is_none())
}

/// A saved section was deleted in the dialog's list, and its planes left the section with it. A dialog
/// that was editing one of them goes on as a new plane, and no longer saves over the section it was
/// opened on if that is gone or has other planes (#32599).
pub(crate) fn saved_deleted(app: &SolveApp, d: &mut Dialog) {
    let s = &app.session;
    let Kind::Section { edit: now, .. } = &d.kind else { return };
    let gone = now.is_some() && !edited(app, d, *now).is_some_and(|id| on_show(s, id));
    let mut lost = false;
    if let Kind::Section { edit, .. } = &mut d.kind
        && gone
    {
        *edit = None;
        lost = true;
    }
    if !saved_now(s, d).is_some_and(|x| !lost || x.planes.len() == 1) {
        forget_saved(d);
    }
}

/// One pick keeps its name in the Plane field. Only a combination needs a list.
pub(super) fn sync_list(d: &mut Dialog) {
    if let Some(input) = d.inputs.first_mut() {
        input.multi = input.items.len() > 1;
        d.listed = input.multi.then_some(0);
        d.list_hover = None;
    }
}

type Line = (Vec3, Vec3);
#[derive(Clone, Copy)]
pub(crate) enum Reference {
    Support(Plane),
    Axis(Line),
    Point(Vec3),
}

pub(crate) fn reference(s: &Session, item: &Sel) -> Option<Reference> {
    use Reference::*;
    let world = || crate::open_meshing::session_world(s);
    match item {
        Sel::Plane { .. } | Sel::Face { .. } => super::section_support(s, item).map(Support).or_else(|| super::round_axis(s, item).map(Axis)),
        Sel::Edge { body, index, .. } => construct::line_of_edge(world().body(body)?, *index).ok().map(Axis),
        Sel::Axis { name, feature } => super::datum_axis(s, name, *feature, true).map(Axis),
        Sel::SketchCurve { id, .. } => {
            construct::sketch_line(&world(), super::picks_sketch_in(s, std::slice::from_ref(item), None)?, id).ok().map(Axis)
        }
        Sel::ExternalSketchCurve { sketch, id } => construct::sketch_line(&world(), *sketch, id).ok().map(Axis),
        Sel::ConstructionPoint { name, feature } => super::point_of_pick(s, name, *feature)
            .or_else(|| {
                solidcraft_engine::view::construction_points(s)
                    .into_iter()
                    .find_map(|(id, n, p)| feature.map_or(n == *name, |f| f == id).then_some(p))
            })
            .or_else(|| if feature.is_none() { s.origin_point(name) } else { None })
            .map(Point),
        Sel::Vertex { point, .. } => Some(Point(*point)),
        Sel::SketchPoint { id } => {
            let (sketch, id) =
                id.split_once(':').and_then(|(n, id)| Some((n.parse().ok()?, id))).or_else(|| Some((s.active_sketch?, id.as_str())))?;
            super::sketch_point_of_pick(s, sketch, id).map(Point)
        }
        Sel::ExternalSketchPoint { sketch, id } => super::sketch_point_of_pick(s, *sketch, id).map(Point),
        Sel::PlacedSketchPoint { sketch, id, path } => world().placed_sketch_point(*sketch, path, id).map(|(p, _)| Point(p)),
        _ => None,
    }
}

/// Incomplete is different from impossible. Keep collecting references in the first
/// case and leave the last valid picks intact in the second.
fn resolve(s: &Session, items: &[Sel], placement: &Placement) -> Result<Option<Plane>, String> {
    if items.len() > 3 {
        return Err(tr!("section.refs_limit").into());
    }
    let (mut support, mut lines, mut points) = (None, Vec::new(), Vec::new());
    for item in items {
        match reference(s, item).ok_or_else(|| tr!("section.refs_tip").to_owned())? {
            Reference::Support(p) if support.is_none() => support = Some(p),
            Reference::Support(_) => return Err(tr!("section.refs_limit").into()),
            Reference::Axis(l) => lines.push(l),
            Reference::Point(p) => points.push(p),
        }
    }
    let (lines, points) = (lines.as_slice(), points.as_slice());
    if let Some(mut plane) = support {
        // A support fixes depth. Project the first point onto it and turn X in
        // the support, keeping its normal even for an oblique direction.
        let invalid = || tr!("section.refs_direction").to_string();
        let n = plane.normal();
        if let Some(&p) = points.first() {
            plane.origin = plane.intersect_ray(p, n).ok_or_else(invalid)?;
        }
        let local = match (lines, points) {
            ([], [] | [_]) => return Ok(Some(plane)),
            ([(_, dir)], [] | [_]) => plane.dir_to_local(*dir),
            ([], [_, b]) => plane.to_local(*b),
            _ => return Err(tr!("section.refs_limit").into()),
        };
        let (_, direction) = solidcraft_kernel::datum::line_through_points(Vec3::ZERO, plane.dir_to_world(local)).map_err(|_| invalid())?;
        let [x, y, _] = cad_geom::frame::z_frame(n.into(), Some(direction.into())).map_err(|_| invalid())?;
        return Ok(Some(Plane { x: x.into(), y: y.into(), ..plane }));
    }
    if let ([(o, dir)], [] | [_]) = (lines, points)
        && placement.normal
    {
        return Plane::from_normal(points.first().copied().unwrap_or(*o), *dir).map(Some).ok_or_else(|| tr!("section.refs_tip").into());
    }
    let plane = match (lines, points) {
        ([], [] | [_] | [_, _]) | ([_], []) => return Ok(None),
        ([a, b], []) if !placement.normal => construct::through_lines(*a, *b),
        ([l], [p]) => construct::through_axis_point(*l, *p),
        ([], [a, b, c]) => construct::through_points(*a, *b, *c),
        _ => return Err(tr!("section.refs_limit").into()),
    }
    .map_err(|e| e.to_string())?;
    // Swapping the two bores must not swap the material being inspected. Preserve
    // both tilt axes on a reorder while editing, even if the tilt is nonzero.
    if let Some(last) = placement.last.filter(|last| solidcraft_kernel::planar::same_plane(last, &plane)) {
        return Ok(Some(last));
    }
    Ok(Some(if construct::canonical_dir(plane.normal()) == plane.normal() { plane } else { plane.flipped(false) }))
}

pub(super) fn base(s: &Session, d: &Dialog, preview: bool) -> Result<Plane, String> {
    let Kind::Section { placement, to_box, .. } = &d.kind else { return Err(tr!("section.refs_tip").into()) };
    if to_box.on() {
        // Its picks are the box's parts: there is no plane to show or turn.
        return Err(tr!("section.refs_tip").into());
    }
    if let Some(frame) = placement.frame {
        return Ok(frame);
    }
    let items = sels(d, 0);
    if items.is_empty()
        && let Some(p) = d.extra.get("plane")
    {
        let v = |k: &str| p.get(k).and_then(|v| serde_json::from_value::<[f64; 3]>(v.clone()).ok()).map(Vec3::from);
        return v("normal").and_then(|n| Plane::from_normal(v("origin").unwrap_or(Vec3::ZERO), n)).ok_or_else(|| tr!("section.refs_tip").into());
    }
    // Only the viewport can reuse the previous cut. Save and Apply require complete picks.
    let previous = if preview && placement.replace.is_some() && !items.is_empty() { placement.last } else { None };
    match (resolve(s, items, placement), previous) {
        (Ok(Some(frame)), _) => Ok(frame),
        (_, Some(last)) => Ok(last),
        (Err(why), None) => Err(why),
        (Ok(None), None) => Err(if items.is_empty() {
            tr!("section.refs_tip").into()
        } else if items.iter().any(|i| matches!(reference(s, i), Some(Reference::Axis(_)))) {
            tr!("section.refs_line").into()
        } else {
            tr!("section.refs_points").into()
        }),
    }
}

/// Whether a Section Analysis still needs picks to have a plane: Plane stays the active field.
pub(super) fn awaits_plane(s: &Session, d: &Dialog) -> bool {
    super::section_box::by_plane(&d.kind) && base(s, d, false).is_err()
}

/// Whether the view offers picks for this dialog's active input. A Section Analysis offers them
/// only while Plane is the active field, or while Follow reference or the pivot waits for a pick
/// (#44065); one cut to a box, whose picks are its parts, and every other dialog offer them all along.
pub(crate) fn offers_picks(d: &Dialog) -> bool {
    match &d.kind {
        Kind::Section { placement, to_box, .. } if !to_box.on() => placement.waits_for_pick() || !d.picks_idle,
        _ => true,
    }
}

/// Whether the pivot's Pick choice waits for a point.
pub(crate) fn picks_pivot(d: &Dialog) -> bool {
    matches!(&d.kind, Kind::Section { placement, to_box, .. } if !to_box.on() && placement.target != 0)
}

/// Whether a click or a marquee in the view picks for this Section Analysis: while the view offers
/// picks, and until there is a plane. Otherwise the plane would change with nothing to show it first.
pub(crate) fn takes_picks(s: &Session, d: &Dialog) -> bool {
    offers_picks(d) || awaits_plane(s, d)
}

pub(super) fn remove(s: &Session, d: &mut Dialog, row: usize) {
    let Kind::Section { placement, .. } = &mut d.kind else { return };
    if let Some(input) = d.inputs.first_mut()
        && row < input.items.len()
    {
        input.items.remove(row);
        placement.point_types.retain(|(sel, _)| input.items.contains(sel));
        let following = placement.follow.is_some();
        placement.frame = None;
        placement.replace = Some(row);
        placement.target = 0;
        placement.xy = None;
        d.error = None;
        d.extra.remove("pivot");
        d.extra.remove("plane");
        sync_list(d);
        if following {
            follow::follow(s, d);
        }
    }
}

/// Plan a click without touching the actual dialog, including replacement at the
/// original index for a three-point frame.
fn proposal(s: &Session, d: &Dialog, sel: Sel) -> Result<Vec<Sel>, String> {
    let Kind::Section { placement, .. } = &d.kind else { return Err(tr!("section.refs_tip").into()) };
    let mut items = sels(d, 0).to_vec();
    if let Some(i) = items.iter().position(|x| selection::same_item(x, &sel)) {
        // A lone plane or flat face still takes the latest pick, including its position.
        if items.len() == 1 && matches!(reference(s, &sel), Some(Reference::Support(_))) {
            items[i] = sel;
        } else {
            items.remove(i);
        }
    } else {
        if matches!(reference(s, &sel), Some(Reference::Support(_)))
            && let Some(i) = items.iter().position(|x| matches!(reference(s, x), Some(Reference::Support(_))))
        {
            items.remove(i);
        }
        if items.len() >= 3 {
            return Err(tr!("section.refs_limit").into());
        }
        items.insert(placement.replace.unwrap_or(items.len()).min(items.len()), sel);
    }
    Ok(items)
}

fn shift_alone(held: crate::tool_modifiers::Held) -> bool {
    use crate::tool_modifiers::{Match, ModifierCombo};
    ModifierCombo::SHIFT.matches(held, Match::Exact)
}

/// Whether this is a new cut by a plane, complete, that a Shift-click may keep.
fn can_start_next(s: &Session, d: &Dialog) -> bool {
    let Kind::Section { placement, add: true, edit: None, .. } = &d.kind else { return false };
    super::section_box::by_plane(&d.kind)
        && !placement.waits_for_pick()
        && placement.replace.is_none()
        && d.inputs.first().is_some_and(|input| !input.items.is_empty() && !matches!(resolve(s, &input.items, placement), Ok(None)))
}

/// While Shift is held the view offers the supports a Shift-click starts the next cut from, also
/// with another field than Plane active: it keeps the current cut, so nothing changes unseen
/// (#33461, #44065). Called before the view looks what is under the pointer.
pub(crate) fn offer_next(app: &mut SolveApp, held: crate::tool_modifiers::Held) {
    let ready = shift_alone(held) && app.applying.is_none() && !crate::view_windows::is_clean(app);
    let Some(d) = app.dialog.as_mut() else { return };
    let offers = ready && can_start_next(&app.session, d);
    if let Kind::Section { placement, .. } = &mut d.kind {
        placement.offers_next = offers;
    }
}

/// Whether the view offers `item` as the support of the next cut ([`offer_next`]).
pub(super) fn is_next(s: &Session, d: &Dialog, item: &Sel) -> bool {
    matches!(&d.kind, Kind::Section { placement, .. } if placement.offers_next)
        && matches!(reference(s, item), Some(Reference::Support(_)))
        && !sels(d, 0).iter().any(|old| selection::same_item(old, item))
}

/// Only a new support starts another cut. Points, axes and replacing a row
/// still build one frame, and an edit never saves on a pick.
pub(crate) fn shift_click(app: &mut SolveApp, sel: &Sel, held: crate::tool_modifiers::Held) -> bool {
    if !shift_alone(held) || app.applying.is_some() {
        return false;
    }
    let clean = crate::view_windows::is_clean(app);
    let Some(d) = app.dialog.as_mut() else { return false };
    if !can_start_next(&app.session, d) || !matches!(reference(&app.session, sel), Some(Reference::Support(_))) {
        return false;
    }
    let Kind::Section { placement, .. } = &mut d.kind else { return false };
    let Some(input) = d.inputs.first() else { return false };
    // Consume the gesture in Clean View without replacing the support or
    // leaving a pick for the dialog to apply when it reappears.
    if !clean && !input.items.iter().any(|old| selection::same_item(old, sel)) {
        // A refused pick left the previous support intact. Check both cuts afresh.
        d.error = None;
        placement.next = Some(sel.clone());
    }
    true
}

/// Apply starts the next cut square to its support, turning about the view's centre.
pub(super) fn reset_after_apply(d: &mut Dialog) {
    if let Kind::Section { rx, ry, placement, .. } = &mut d.kind {
        **placement = Default::default();
        (*rx, *ry) = ("0 deg".into(), "0 deg".into());
        sync_list(d);
        for key in ["turn0", "pivot", "pivot_grab"] {
            d.extra.remove(key);
        }
    }
}

/// Try both cuts before committing either. The engine counts slice walls and
/// hidden planes and rejects coincident cuts. Restoring a hidden cut is not an add.
pub(super) fn check_next(app: &SolveApp, d: &Dialog, pick: &Sel) -> Result<(), String> {
    let s = &app.session;
    let refused = || tr!("section.apply_refused").to_owned();
    if s.doc.saved_sections.len() + 2 > solidcraft_engine::doc::saved_sections::MAX_SAVED_SECTIONS {
        return Err(refused());
    }
    let mut next = d.clone();
    if let Some(input) = next.inputs.first_mut() {
        input.items.clear();
    }
    reset_after_apply(&mut next);
    next.pick(s, pick.clone());
    let mut state = s.section_state();
    for draft in [d, &next] {
        let mut commands = super::apply_commands(app, draft)?;
        let [(_, params)] = commands.as_mut_slice() else { return Err(refused()) };
        // As in the viewport, avoid copying the design just to preview a fixed plane.
        if let Some(fields) = params.as_object_mut()
            && !fields.contains_key("follow")
        {
            fields.remove("save");
        }
        let count = state.planes.len() + state.hidden.len();
        state = s.section_preview(state, params);
        if state.planes.len() + state.hidden.len() != count + 1 {
            return Err(refused());
        }
    }
    Ok(())
}

pub(crate) fn pick(s: &Session, d: &mut Dialog, sel: Sel) {
    let Kind::Section { placement, .. } = &d.kind else { return };
    d.error = None;
    if placement.reattach {
        follow::pick(s, d, &sel);
        return;
    }
    if placement.target != 0 || (sels(d, 0).is_empty() && d.extra.contains_key("plane") && matches!(reference(s, &sel), Some(Reference::Point(_)))) {
        let Some(Reference::Point(p)) = reference(s, &sel) else {
            d.error = Some(tr!("section.refs_snap").into());
            return;
        };
        if placement.target != 1 {
            keep_on(s, d, p);
        }
        set_pivot(d, p);
        if let Kind::Section { placement, .. } = &mut d.kind {
            placement.target = 0;
        }
        return;
    }
    match proposal(s, d, sel) {
        Ok(items) => accept(s, d, items),
        Err(e) => d.error = Some(e),
    }
}

pub(super) fn accept(s: &Session, d: &mut Dialog, items: Vec<Sel>) {
    let Kind::Section { placement, .. } = &d.kind else { return };
    d.error = None;
    if placement.reattach {
        if let [sel] = items.as_slice() {
            follow::pick(s, d, sel);
        }
        return;
    }
    let following = placement.follow.is_some();
    let previous = sels(d, 0);
    let removed =
        if items.len() < previous.len() { previous.iter().position(|old| !items.iter().any(|item| selection::same_item(old, item))) } else { None };
    let frame = match resolve(s, &items, placement) {
        Ok(frame) => frame,
        Err(e) => {
            d.error = Some(e);
            return;
        }
    };
    if let Kind::Section { placement, .. } = &mut d.kind {
        placement.point_types.retain(|(sel, _)| items.contains(sel));
        placement.frame = None;
        placement.last = frame.or(placement.last);
        placement.xy = None;
        placement.replace = removed;
        if items.is_empty() {
            **placement = Placement::default();
        }
    }
    d.extra.remove("pivot");
    d.extra.remove("plane");
    if let Some(input) = d.inputs.first_mut() {
        input.items = items;
    }
    sync_list(d);
    if following && !sels(d, 0).is_empty() {
        follow::follow(s, d);
    }
}

/// With Face the View on, a new cut keeps the side away from the viewer, so its cut face is in
/// sight (#30096). Each plane picked is turned once: Keep, the angles and a turn of the view
/// afterwards leave the side as it is. Seen edge-on, the plane keeps its own side. Whether the
/// kept side changed.
pub(super) fn face_view(app: &SolveApp, d: &mut Dialog) -> bool {
    // A box has no side to turn. The plane it stands in for stays the one already turned.
    if super::section_box::on(&d.kind) {
        return false;
    }
    let on = app.preferences.section_faces_view;
    let Kind::Section { add, edit, offset, placement, .. } = &d.kind else { return false };
    let faced = placement.faced;
    if !on || !*add || edit.is_some() {
        if faced.is_some()
            && let Kind::Section { placement, .. } = &mut d.kind
        {
            placement.faced = None;
        }
        return false;
    }
    let s = &app.session;
    let Ok(picked) = base(s, d, false) else { return false };
    // A point or line that joins the pick moves the origin within the plane: still the same one.
    if faced.is_some_and(|last| {
        solidcraft_kernel::planar::same_plane(&last, &picked) && super::same_cut((Vec3::ZERO, last.normal()), (Vec3::ZERO, picked.normal()))
    }) {
        return false;
    }
    let (Ok((cut, _)), Ok(depth)) = (section_cut(s, d), crate::length_input::eval_or_zero(&s.doc, offset, ValueKind::Length)) else { return false };
    let side = super::eye_side(app, cut.offset(-depth).origin, cut.normal());
    let Kind::Section { flip, slice, placement, .. } = &mut d.kind else { return false };
    placement.faced = Some(picked);
    let turned = side.abs() > 1e-9 && !*slice && *flip != (side < 0.0);
    if turned {
        *flip = !*flip;
    }
    turned
}

pub(super) fn set_pivot(d: &mut Dialog, p: Vec3) {
    d.extra.insert("pivot".into(), json!([p.x, p.y, p.z]));
    if let Kind::Section { placement, .. } = &mut d.kind {
        placement.xy = None;
    }
}

pub(super) fn keep_on(s: &Session, d: &mut Dialog, p: Vec3) {
    if let Ok((cut, _)) = section_cut(s, d) {
        let to = cad_geom::affine::distance_along(p.into(), cut.normal().into(), cut.origin.into());
        if let Kind::Section { offset, .. } = &mut d.kind
            && to.is_finite()
            && depth(s, offset).is_none_or(|v| (v - to).abs() > 1e-9)
        {
            *offset = crate::length_input::precise(&s.doc, to);
        }
    }
}

/// A ghost is deliberately separate from the clipping state. Clipping a bore on
/// hover could remove the very rim under the pointer before the click arrives.
pub(crate) fn hover(app: &SolveApp, d: &Dialog) -> Option<Sel> {
    if d.list_hover.is_some() || !offers_picks(d) {
        return None;
    }
    d.candidate(&app.session, app.viewport.hover.as_ref()?)
}

pub(crate) fn ghost(s: &Session, d: &Dialog, item: &Sel) -> Option<(Plane, bool)> {
    let Kind::Section { placement, offset, flip, slice, .. } = &d.kind else { return None };
    let distance = if placement.reattach { follow::replacement_offset(placement).unwrap_or(offset) } else { offset };
    let depth = depth(s, distance)?;
    let cut = if placement.reattach {
        super::section_turn(s, d, follow::ghost(s, d, item)?).ok()?.0.offset(-depth)
    } else if placement.target != 0
        || (sels(d, 0).is_empty() && d.extra.contains_key("plane") && matches!(reference(s, item), Some(Reference::Point(_))))
    {
        let Reference::Point(p) = reference(s, item)? else { return None };
        let (mut cut, _) = section_cut(s, d).ok()?;
        cut.origin = if placement.target == 1 { cut.offset(-depth).intersect_ray(p, cut.normal())? } else { p };
        cut
    } else {
        let items = proposal(s, d, item.clone()).ok()?;
        let base = resolve(s, &items, placement).ok()?;
        super::section_turn(s, d, base?).ok()?.0.offset(-depth)
    };
    Some((if *flip { cut.flipped(false) } else { cut }, *slice))
}

pub(crate) fn alternatives(s: &Session, hit: &Hit) -> Vec<(Hit, Sel)> {
    let Hit::Edge { body, index, point, .. } = hit else { return Vec::new() };
    let world = crate::open_meshing::session_world(s);
    let Some(b) = world.body(body) else { return Vec::new() };
    let centre = solidcraft_kernel::datum::edge_circle(&b.body, *index).ok().map(|(p, ..)| p);
    let at = solidcraft_kernel::picks::edge_closest_point(&b.body, *index, *point).ok().flatten();
    [centre, at].into_iter().flatten().map(|p| (hit.clone(), Sel::Vertex { body: body.clone(), point: p })).collect()
}

fn point_type(app: &SolveApp, hit: &Hit, sel: &Sel) -> Option<&'static str> {
    use solidcraft_engine::snap::SnapKind;
    let Sel::Vertex { body: owner, point } = sel else { return None };
    if let Hit::Edge { body, index, .. } = hit {
        let world = crate::open_meshing::session_world(&app.session);
        let b = world.body(body)?;
        return Some(if solidcraft_kernel::datum::edge_circle(&b.body, *index).is_ok_and(|(c, ..)| c == *point) {
            "section.refs_centre"
        } else {
            "section.refs_at"
        });
    }
    Some(match crate::snap_wake::snapped(app, owner, *point).map(|(_, p)| p.kind) {
        Some(SnapKind::Centre | SnapKind::FaceCentre) => "section.refs_centre",
        Some(SnapKind::Middle) => "section.refs_middle",
        _ => "ui.point",
    })
}

pub(crate) fn point_label(app: &SolveApp, hit: &Hit, sel: &Sel) -> Option<&'static str> {
    point_type(app, hit, sel).map(solidcraft_ui_text::tr_by_id)
}

pub(crate) fn note_point(app: &SolveApp, d: &mut Dialog, hit: &Hit, item: &Sel) {
    if let Kind::Section { placement, .. } = &mut d.kind
        && selection::items(&d.inputs, 0).contains(item)
        && let Some(id) = point_type(app, hit, item)
    {
        placement.point_types.retain(|(sel, _)| sel != item);
        placement.point_types.push((item.clone(), id));
    }
}

pub(crate) fn point_text(body: &str, point: Vec3, kind: &str) -> String {
    let coords = crate::snap_wake::label(point);
    if body.is_empty() { format!("{kind} · {coords}") } else { format!("{body} · {kind} · {coords}") }
}

pub(super) fn saved_point(d: &Dialog, item: &Sel, body: &str, point: Vec3) -> String {
    point_text(body, point, saved_type(d, item).unwrap_or_else(|| tr!("ui.point")))
}

fn saved_type(d: &Dialog, item: &Sel) -> Option<&'static str> {
    let Kind::Section { placement, .. } = &d.kind else { return None };
    placement.point_types.iter().find_map(|(sel, id)| (sel == item).then(|| solidcraft_ui_text::tr_by_id(id)))
}

pub(super) fn apply_hint() -> Field<'static> {
    Field::hint("section_apply", tr!("section.apply_hint")).with_help(tr!("section.apply_help"))
}

pub(super) fn rows(app: &SolveApp, d: &mut Dialog, host: &mut impl ToolBody) -> bool {
    let s = &app.session;
    follow::rows(s, d, host);
    let items = sels(d, 0);
    if matches!(&d.kind, Kind::Section { placement,.. } if placement.follow.is_none() && !placement.reattach)
        && matches!(items.first(), Some(Sel::Plane { name, .. }) if !matches!(name.as_str(), "XY" | "XZ" | "YZ"))
    {
        render(host, [Field::hint("section_plane_copy", tr!("section.plane_copy_hint"))]);
    }
    let one_axis = items.iter().filter(|x| matches!(reference(s, x), Some(Reference::Axis(_)))).count() == 1
        && !items.iter().any(|x| matches!(reference(s, x), Some(Reference::Support(_))));
    let reference_pivot = one_axis || items.len() > 1;
    if one_axis && let Kind::Section { placement, .. } = &mut d.kind {
        let mut normal = usize::from(placement.normal);
        render(host, [Field::choice("section_axis", "Axis", &mut normal, &["section.refs_through", "section.refs_normal"])]);
        if placement.normal != (normal == 1) {
            placement.normal = normal == 1;
            placement.xy = None;
            d.error = None;
            d.extra.remove("pivot");
        }
    }
    if let Some(item) = hover(app, d) {
        let text = match (&item, app.viewport.hover.as_ref().and_then(|hit| point_label(app, hit, &item))) {
            (Sel::Vertex { body, point }, Some(kind)) => point_text(body, *point, kind),
            _ => super::selection_label(s, app.preferences.origin_plane_names, d, &input(), &item),
        };
        render(host, [Field::hint("section_hover", &text)]);
    }
    if !sels(d, 0).is_empty()
        && let Err(why) = base(s, d, false)
    {
        render(host, [Field::hint("section_references", &why)]);
    }
    // A parameter may have changed without a keystroke in either coordinate field.
    // Resolve the pivot in the old frame before an angle edit turns the plane.
    refresh_pivot(s, d);
    // On a single support the view centre only locates the rings. Until the user
    // sets a pivot, typed angles leave Distance (including its expression) alone.
    let explicit = super::section_pivot(d);
    let pivot = if explicit.is_some() || reference_pivot { section_shown(app, d).map(|(p, _)| p).or(explicit) } else { None };
    let Kind::Section { offset, rx, ry, .. } = &mut d.kind else { return false };
    let before = (rx.clone(), ry.clone());
    let enter = render(
        host,
        [Field::expr("distance", "Distance", offset, ""), Field::expr("section_rx", "X Angle", rx, ""), Field::expr("section_ry", "Y Angle", ry, "")],
    );
    if (before.0 != *rx || before.1 != *ry)
        && let Some(p) = pivot
    {
        set_pivot(d, p);
        keep_on(s, d, p);
    }
    enter
}

fn refresh_pivot(s: &Session, d: &mut Dialog) {
    if let Kind::Section { placement, .. } = &d.kind
        && let Ok(Some(uv)) = placement.coordinates(s)
        && let Ok((cut, _)) = section_cut(s, d)
    {
        let p = cut.to_world(uv);
        if super::section_pivot(d) != Some(p) {
            d.extra.insert("pivot".into(), json!([p.x, p.y, p.z]));
        }
    }
}

pub(super) fn pivot_rows(app: &SolveApp, d: &mut Dialog, host: &mut impl ToolBody) -> bool {
    let s = &app.session;
    let Some((centre, _)) = section_shown(app, d) else { return false };
    let Ok((cut, _)) = section_cut(s, d) else { return false };
    let Kind::Section { placement, .. } = &mut d.kind else { return false };
    let mut current = placement.xy.clone().unwrap_or_else(|| {
        let uv = cut.to_local(centre);
        [uv.x, uv.y].map(|v| crate::length_input::precise(&s.doc, v))
    });
    let old = current.clone();
    let [x, y] = &mut current;
    let enter = render(
        host,
        [Field::section(
            "section_pivot",
            "section.refs_pivot",
            false,
            vec![
                Field::choice(
                    "section_point",
                    "section.refs_pick",
                    &mut placement.target,
                    &["section.refs_add", "section.refs_pivot", "section.refs_move"],
                ),
                Field::expr("section_pivot_x", "X", x, ""),
                Field::expr("section_pivot_y", "Y", y, ""),
            ],
        )],
    );
    if old != current {
        placement.xy = Some(current);
        refresh_pivot(s, d);
    }
    enter
}
