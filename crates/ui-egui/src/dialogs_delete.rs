//! The Delete window: what to delete (faces, bodies, components or features, one row of icons),
//! whether it is deleted or only removed from here on, and what else goes with it or fails
//! without it. The Delete key opens it when a delete isn't clean ([`crate::delete::checked`]), and
//! Modify ▸ Delete with nothing selected.
//!
//! Every way in shows the same window: only the icon it starts on and what is picked differ.
//! Going to another icon picks what belongs to the pick there (a face's body, the feature that
//! made it). The live preview runs the delete itself, so what the window lists is what OK does.

use std::collections::BTreeSet;

use serde_json::{Value, json};
use solidcraft_engine::doc::{FeatureKind, ModelState, RefusedHead};
use solidcraft_engine::{Sel, Session};

use crate::SolveApp;
use crate::dialogs::tool_body::{PickLayout, ToolBody, picks_range};
use crate::dialogs::{Dialog, Kind, Vec3};
use crate::selection::{self, SelInput};
use crate::tool_form::{Accessory, Content, Field};

/// What the window deletes: the icon chosen in its first row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    Faces,
    Bodies,
    Components,
    Features,
}

/// The choices of the first row, in the order of its icons.
const WHATS: [What; 4] = [What::Faces, What::Bodies, What::Components, What::Features];
/// Their names, shown on hover.
const NAMES: [&str; 4] = ["delete.face", "delete.body", "delete.component", "delete.feature"];
/// Their icons.
const ICONS: [&str; 4] = ["face", "body", "component", "extrude"];

impl What {
    /// The label of its pick row and what the picks are.
    fn input(self) -> SelInput {
        let accept = match self {
            What::Faces => selection::FACES,
            What::Bodies => selection::BODY_OR_FEATURE,
            What::Components => selection::OCCURRENCES,
            What::Features => selection::FEATURES,
        };
        let input = SelInput::new(self.label(), accept, true);
        if self == What::Faces { input.chains() } else { input }
    }

    /// The label of its pick row.
    fn label(self) -> &'static str {
        match self {
            What::Faces => "Faces",
            What::Bodies => "Bodies",
            What::Components => "Components",
            What::Features => "ui.features",
        }
    }

    /// The words of "select … first" while nothing is picked.
    fn needs(self) -> &'static str {
        match self {
            What::Faces => "select faces first",
            What::Bodies => "select bodies first",
            What::Components => "select components first",
            What::Features => "select features first",
        }
    }
}

/// One thing named in the window's lists.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Row {
    icon: &'static str,
    name: String,
    /// The feature it is, for the view to light it while the pointer is on the row.
    feature: Option<u64>,
}

/// What a delete does beyond what was picked, as the window lists it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Lists {
    also: Vec<Row>,
    fails: Vec<Row>,
    /// The images that take their size and place from a sketch that goes (#24348).
    images: Vec<Row>,
    /// What the delete left alone, for the status line.
    skipped: Option<String>,
    /// What its Delete Faces took beyond the faces picked, for the status line.
    grown: Vec<String>,
}

/// A delete that was checked, as its command, and the design's revision at the check.
type Checked = ((&'static str, Value), u64);

/// The Delete window's own state; what is picked is in the dialog's one input.
#[derive(Clone, Debug)]
pub struct Form {
    pub(crate) what: What,
    /// Delete (`false`) or Remove, where the user chose one for what is picked now.
    action: Option<bool>,
    /// Delete what would fail as well.
    with_failing: bool,
    /// Faces: close the gap they leave.
    pub(crate) heal: bool,
    /// Timeline folders that go with the features picked, which are all that is in them.
    groups: Vec<Value>,
    /// What those folders hold.
    grouped: Vec<Sel>,
    /// The last picks the user made, and the icon they were made under (none for a pick no icon
    /// stands for: an edge, a sketch line). The other icons' picks come from them.
    base: (Option<What>, Vec<Sel>),
    /// What the current icon was filled in with: picks unlike it are the user's own.
    derived: Vec<Sel>,
    /// The lists of the last finished check, shown while the next one runs.
    lists: Lists,
    /// The check those lists were read from ([`crate::preview::PreviewState::answered`]).
    read: Option<u64>,
    /// The feature this window lights in the view, which it puts out again.
    lit: Option<u64>,
    /// The delete the lists are of, and the design's revision then. None where they are of none:
    /// emptied, or not read yet.
    checked: Option<Checked>,
}

impl Form {
    /// A window on `what`, with the picks it stands for.
    fn new(what: What, base: (Option<What>, Vec<Sel>), derived: Vec<Sel>) -> Form {
        Form {
            what,
            action: None,
            with_failing: false,
            heal: true,
            groups: Vec::new(),
            grouped: Vec::new(),
            base,
            derived,
            lists: Lists::default(),
            read: None,
            lit: None,
            checked: None,
        }
    }

    /// Whether it removes what is picked from here on, rather than deleting it. Only bodies and
    /// components can be. A body starts on it: that is what deleting one has always done.
    pub(crate) fn removes(&self) -> bool {
        match self.what {
            What::Faces | What::Features => false,
            What::Bodies => self.action.unwrap_or(true),
            What::Components => self.action.unwrap_or(false),
        }
    }
}

/// The feature that made the face named `name` (`F15:side`).
fn maker_of_name(s: &Session, name: &str) -> Option<u64> {
    let id: u64 = name.strip_prefix('F')?.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()?;
    s.doc.feature(id).map(|f| f.id)
}

/// The feature that made face `index` of `body`: the Pattern or Mirror for a copy's face, whose
/// name is still its original's.
fn maker_of_face(s: &Session, world: &ModelState, body: &str, index: usize, at: Vec3) -> Option<u64> {
    let b = world.body(body)?;
    let copied = |f: &solidcraft_engine::doc::Feature| matches!(f.kind, FeatureKind::Pattern { .. } | FeatureKind::Mirror { .. });
    if s.doc.feature(b.feature).is_some_and(copied) {
        return Some(b.feature);
    }
    let named = solidcraft_engine::doc::naming::face_names(b).get(index).and_then(|name| maker_of_name(s, name));
    named.or_else(|| crate::dialogs::feature_of_face(s, body, index, at))
}

/// The face an edge stands for, by its place in its body: of the two beside it, the one a later
/// feature made (a hole's wall for its rim, the round for a round's edge). None where one feature
/// made both.
fn face_beside(s: &Session, world: &ModelState, body: &str, index: usize) -> Option<usize> {
    let b = world.body(body)?;
    let mesh = b.mesh();
    let names = solidcraft_engine::doc::naming::face_names(b);
    let place = |id: Option<u64>| id.and_then(|id| s.doc.feature_index(id));
    let mut beside: Vec<(usize, Option<usize>)> = Vec::new();
    for face in mesh.edge_faces.get(index)? {
        let face = *face as usize;
        beside.push((face, place(names.get(face).and_then(|name| maker_of_name(s, name)))));
    }
    let latest = beside.iter().map(|(_, at)| *at).max()??;
    let mut of_latest = beside.iter().filter(|(_, at)| *at == Some(latest));
    let (face, _) = of_latest.next()?;
    of_latest.next().is_none().then_some(*face)
}

/// The pick of the face an edge stands for ([`face_beside`]), near the edge. None as well where no
/// point picks that face alone: a pick of another face would delete that one.
fn face_of_edge(s: &Session, world: &ModelState, body: &str, index: usize) -> Option<Sel> {
    let face = face_beside(s, world, body, index)?;
    let b = world.body(body)?;
    let near = b.mesh().edges.get(index).map(|line| selection::polyline_mid(line));
    let clear = near.and_then(|near| b.body.face_point_clear_of_edges(face, near, b.body.size() * 1e-2).ok().flatten());
    let point = picks_face(&b.body, face, clear).or_else(|| picks_face(&b.body, face, b.body.point_inside_face(face).ok()))?;
    Some(Sel::Face { body: body.to_string(), index: face, point })
}

/// `point` where a pick there finds face `face` of `body`, as the delete looks it up again.
pub(crate) fn picks_face(body: &solidcraft_engine::kernel::Body, face: usize, point: Option<Vec3>) -> Option<Vec3> {
    point.filter(|point| matches!(body.face_at_point(*point), Ok(Some(found)) if found == face))
}

/// The sketch a pick outside the sketch being edited is in.
fn sketch_of(sel: &Sel) -> Option<u64> {
    match sel {
        Sel::SketchCurve { sketch: Some(sketch), .. }
        | Sel::ExternalSketchCurve { sketch, .. }
        | Sel::ExternalSketchPoint { sketch, .. }
        | Sel::PlacedSketchPoint { sketch, .. }
        | Sel::Profile { sketch, .. } => Some(*sketch),
        _ => None,
    }
}

/// The body a pick is on, or is.
fn body_of(sel: &Sel) -> Option<&str> {
    match sel {
        Sel::Body { name } => Some(name),
        Sel::Face { body, .. } | Sel::Edge { body, .. } | Sel::Vertex { body, .. } => Some(body).filter(|b| !b.is_empty()).map(String::as_str),
        _ => None,
    }
}

/// The bodies `sel` stands for: its own, those on a placement, or those a feature made.
fn bodies_of(s: &Session, world: &ModelState, sel: &Sel) -> Vec<String> {
    if let Some(body) = body_of(sel) {
        return world.body(body).map(|b| b.name.clone()).into_iter().collect();
    }
    if let Sel::Occurrence { path } = sel {
        return s.occurrence_bodies_shared(path, true).map(|b| b.to_vec()).unwrap_or_default();
    }
    match crate::timeline::feature_of_sel(&s.doc, sel) {
        Some(id) => world.bodies.iter().filter(|b| b.feature == id).map(|b| b.name.clone()).collect(),
        None => Vec::new(),
    }
}

/// What tells two picks apart: a face by its place in its body, whatever point it was clicked at.
fn key(sel: &Sel) -> String {
    match sel {
        Sel::Face { body, index, .. } => format!("{index} {body}"),
        _ => serde_json::to_string(sel).unwrap_or_default(),
    }
}

/// What `picks` stand for under the icon `to`: a face's body, its component, the feature that made
/// it, and back again as far as that is one answer. Empty when nothing there belongs to them.
fn derive(s: &Session, to: What, picks: &[Sel]) -> Vec<Sel> {
    let world = crate::open_meshing::session_world(s);
    let mut out: Vec<Sel> = Vec::new();
    let mut have = std::collections::HashSet::new();
    let mut add = |sel: Sel| {
        if have.insert(key(&sel)) {
            out.push(sel);
        }
    };
    for sel in picks {
        match to {
            What::Faces => match sel {
                Sel::Face { body, .. } if world.body(body).is_some_and(|b| !b.body.is_mesh()) => add(sel.clone()),
                Sel::Edge { body, index, .. } => face_of_edge(s, &world, body, *index).into_iter().for_each(&mut add),
                _ => {}
            },
            What::Bodies => bodies_of(s, &world, sel).into_iter().map(|name| Sel::Body { name }).for_each(&mut add),
            What::Components => match sel {
                Sel::Occurrence { path } if !path.is_empty() => add(sel.clone()),
                _ => {
                    let placed = |body: &String| crate::dialogs::occurrence_path_of_body(s, body);
                    bodies_of(s, &world, sel).iter().filter_map(placed).map(|path| Sel::Occurrence { path }).for_each(&mut add);
                }
            },
            What::Features => {
                let made = if let Some(id) = crate::timeline::feature_of_sel(&s.doc, sel).or_else(|| sketch_of(sel)) {
                    vec![id]
                } else {
                    let face = match sel {
                        Sel::Edge { body, index, point } => face_beside(s, &world, body, *index).map(|face| (body, face, *point)),
                        Sel::Face { body, index, point } => Some((body, *index, *point)),
                        _ => None,
                    };
                    match face {
                        Some((body, index, point)) => maker_of_face(s, &world, body, index, point).into_iter().collect(),
                        _ => bodies_of(s, &world, sel).iter().filter_map(|name| world.body(name)).map(|b| b.feature).collect(),
                    }
                };
                made.into_iter().filter(|id| s.doc.feature(*id).is_some()).map(|id| Sel::Feature { id }).for_each(&mut add);
            }
        }
    }
    out
}

/// The icon the window starts on for `picks`, all of one kind; none where it has nothing to offer
/// for them (an origin plane, a joint origin, or picks of several kinds).
fn starts_on(s: &Session, picks: &[Sel]) -> Option<What> {
    let world = crate::open_meshing::session_world(s);
    let mut found = None;
    for sel in picks {
        let what = match sel {
            // A mesh's faces are its triangles: a pick of one is the mesh.
            Sel::Face { body, .. } if world.body(body)?.body.is_mesh() => What::Bodies,
            Sel::Face { .. } => What::Faces,
            Sel::Body { .. } | Sel::Vertex { .. } => What::Bodies,
            Sel::Occurrence { path } if !path.is_empty() => What::Components,
            Sel::Edge { .. } => What::Features,
            _ if sketch_of(sel).is_some() => What::Features,
            _ => crate::timeline::feature_of_sel(&s.doc, sel).map(|_| What::Features)?,
        };
        if *found.get_or_insert(what) != what {
            return None;
        }
    }
    found
}

/// Whether the window can open now: another dialog or tool keeps its place, and a sketch, a
/// drawing or a form being edited deletes its own things.
fn free(app: &SolveApp) -> bool {
    app.dialog.is_none()
        && app.tool.is_none()
        && app.applying.is_none()
        && app.session.active_sketch.is_none()
        && app.session.active_sheet_sketch.is_none()
        && !crate::drawing_workspace::active(app)
        && !crate::forms_prototype::open(app)
}

/// The window on `picks` with the icon `what` chosen.
fn window(s: &Session, what: What, picks: Vec<Sel>) -> Dialog {
    // Picks the icon stands for are the user's own; others are only where its picks come from.
    let items = derive(s, what, &picks);
    let own = starts_on(s, &picks) == Some(what) && items == picks;
    let mut input = what.input();
    input.items.clone_from(&items);
    Dialog::new(Kind::Delete(Box::new(Form::new(what, (own.then_some(what), picks), items))), vec![input])
}

/// Modify ▸ Delete with nothing selected, Remove and Delete Face (`command` is Remove or Delete
/// Face): the window on what is selected, or empty, on bodies or on faces. Remove starts it on
/// removing: faces and features can't be, so it takes their bodies. Delete Face starts it on faces.
pub(crate) fn start(app: &SolveApp, command: &str) -> Option<Dialog> {
    if !matches!(command, "solid.remove" | "face.delete") || app.session.active_sketch.is_some() {
        return None;
    }
    // Select All names no body itself.
    let picks: Vec<Sel> = app.session.selected_items().unwrap_or_default();
    let removes = command == "solid.remove";
    let fits = starts_on(&app.session, &picks);
    let what = match fits {
        _ if !removes => What::Faces,
        Some(What::Components) => What::Components,
        _ => What::Bodies,
    };
    // A feature stands for its bodies, whatever they are later.
    let made = |x: &Sel| matches!(x, Sel::Feature { .. }) && !derive(&app.session, What::Bodies, std::slice::from_ref(x)).is_empty();
    let as_features = removes && !picks.is_empty() && picks.iter().all(made);
    let mut d = window(&app.session, what, if fits.is_some() { picks.clone() } else { Vec::new() });
    if as_features && let Some(input) = d.inputs.first_mut() {
        input.items = picks;
    }
    if let Kind::Delete(form) = &mut d.kind {
        form.heal = crate::dialogs::last_heal(app).unwrap_or(true);
        form.action = removes.then_some(true);
    }
    Some(d)
}

/// Open the window on what a delete asked for (`params`, as `selection.delete` takes them), with
/// what its check found (`report`; none when the delete was refused). `false` when the window
/// can't offer these picks or can't open now: the delete then asks or says why as it did.
pub(crate) fn open(app: &mut SolveApp, params: &Value, report: Option<&Value>) -> bool {
    if !free(app) {
        return false;
    }
    let Some((picks, groups)) = picks_of(app, params) else { return false };
    let Some(what) = starts_on(&app.session, &picks) else { return false };
    let mut d = window(&app.session, what, picks);
    let items = d.inputs.first().map(|i| i.items.clone()).unwrap_or_default();
    if items.is_empty() {
        return false;
    }
    if let Kind::Delete(form) = &mut d.kind {
        if !groups.is_empty() {
            form.grouped.clone_from(&items);
            form.groups = groups;
        }
        if let Some(report) = report {
            form.lists = lists(app, form, &items, report);
        }
    }
    d.take_preselection(&mut app.session);
    if report.is_some()
        && let Kind::Delete(form) = &mut d.kind
    {
        form.checked = command(app, form, &items).ok().map(|asked| (asked, app.session.revision));
    }
    // The window is about the delete asked for last; a card still waiting was about another.
    app.menu.confirm.take_if(|card| card.session == app.session.uid);
    app.view_windows.start_tool_panel(app.docs.current_tab());
    app.dialog = Some(d);
    true
}

/// The picks a delete's parameters name, with the timeline folders that go with them. None when it
/// takes something the window has no icon for (every body, a canvas, a point cloud, a joint).
fn picks_of(app: &SolveApp, params: &Value) -> Option<(Vec<Sel>, Vec<Value>)> {
    let list = |key: &str| params.get(key).and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    let every_body = params.get("all_bodies").and_then(Value::as_bool).unwrap_or(false);
    if every_body || ["canvases", "point_clouds", "joints"].iter().any(|key| !list(key).is_empty()) {
        return None;
    }
    let doc = &app.session.doc;
    let mut picks: Vec<Sel> = list("items").iter().map(|item| serde_json::from_value(item.clone()).ok()).collect::<Option<_>>()?;
    let placed = list("occurrences").iter().filter_map(Value::as_u64);
    let of_components = list("components").iter().filter_map(Value::as_u64).filter_map(|c| doc.occurrence_of(c)).map(|o| o.id);
    for id in placed.chain(of_components) {
        let sel = Sel::Occurrence { path: doc.occurrence_path(id)? };
        if !picks.contains(&sel) {
            picks.push(sel);
        }
    }
    (!picks.is_empty()).then(|| (picks, list("groups").to_vec()))
}

/// The command that deletes or removes `items` as the window stands. The live preview runs it too.
pub(crate) fn command(app: &SolveApp, form: &Form, items: &[Sel]) -> Result<(&'static str, Value), String> {
    if items.is_empty() {
        return Err(form.what.needs().into());
    }
    let mut delete = json!({ "items": items, "preserve_projection_link": true });
    match form.what {
        // Delete Face heals or leaves the gap; it works on one body, and says which faces it took
        // beyond the pick, which the view marks.
        What::Faces => {
            let single = crate::dialogs::single_body(items);
            if !form.heal && single.is_none() {
                return Err("pick faces of one body to leave the gap open".into());
            }
            if let Some(body) = single.filter(|_| !form.heal || app.session.doc.marker.is_none()) {
                let at: Vec<Value> = items
                    .iter()
                    .filter_map(|x| if let Sel::Face { point, .. } = x { Some(json!([point.x, point.y, point.z])) } else { None })
                    .collect();
                return Ok(("face.delete", json!({ "faces": at, "heal": form.heal, "body": body })));
            }
        }
        What::Bodies if form.removes() => {
            // A feature picked in the History stands for its bodies, whatever they are later.
            if items.iter().any(|x| matches!(x, Sel::Feature { .. })) {
                let mut p = json!({});
                crate::dialogs::put_bodies_and_features(&mut p, items, "bodies", "body_features", None);
                return Ok(("solid.remove", p));
            }
        }
        What::Bodies => {
            let made = derive(&app.session, What::Features, items);
            if made.is_empty() {
                return Err("no feature made these bodies".into());
            }
            delete["items"] = json!(made);
        }
        What::Components if form.removes() => {
            let placed: Vec<u64> = items.iter().filter_map(|x| if let Sel::Occurrence { path } = x { path.last().copied() } else { None }).collect();
            return Ok(("solid.remove", json!({ "occurrences": placed })));
        }
        What::Components => {}
        // The folders go only with everything in them.
        What::Features => {
            if !form.groups.is_empty() && form.grouped.iter().all(|x| items.contains(x)) {
                delete["groups"] = json!(form.groups);
            }
        }
    }
    if form.with_failing {
        delete["with_failing"] = json!(true);
    }
    Ok(("selection.delete", delete))
}

/// The lists a delete's `report` makes: what goes beyond what was picked, and what would fail.
fn lists(app: &SolveApp, form: &Form, items: &[Sel], report: &Value) -> Lists {
    let s = &app.session;
    let texts = |key: &str| report[key].as_array().into_iter().flatten().filter_map(Value::as_str);
    let ids = |key: &str| report[key].as_array().into_iter().flatten().filter_map(Value::as_u64);
    let feature = |id: u64, name: &str| Row {
        icon: s.doc.feature(id).map_or("extrude", |f| crate::timeline::icon_of(&f.kind)),
        name: name.to_string(),
        feature: Some(id),
    };
    let joint = |name: &str| Row { icon: "joint", name: name.to_string(), feature: None };
    let body = |icon: &'static str, name: String| Row { icon, name, feature: None };
    let copies = |count: usize| tr!("delete.copies", count = &count.to_string());

    // What was asked for isn't news: the features picked (or that made the bodies picked), and the
    // features inside a component that goes.
    let asked: BTreeSet<u64> = match form.what {
        What::Features | What::Bodies => derive(s, What::Features, items),
        What::Components | What::Faces => Vec::new(),
    }
    .iter()
    .filter_map(|x| if let Sel::Feature { id } = x { Some(*id) } else { None })
    .collect();
    let placements: BTreeSet<u64> = report["deleted_occurrences"].as_array().into_iter().flatten().filter_map(|o| o["occurrence"].as_u64()).collect();
    let gone: BTreeSet<u64> = s.doc.occurrences.iter().filter(|o| placements.contains(&o.id)).map(|o| o.component).collect();
    let stays: BTreeSet<u64> = s.doc.occurrences.iter().filter(|o| !placements.contains(&o.id)).map(|o| o.component).collect();
    let inside = |id: u64| s.doc.feature(id).is_some_and(|f| f.component != 0 && gone.contains(&f.component) && !stays.contains(&f.component));

    let mut also = Vec::new();
    // A child of a component placed several times goes from every copy of its parent.
    if form.what == What::Components {
        let shared = |x: &Sel| if let Sel::Occurrence { path } = x { s.occurrence_id_scope_count(*path.last()?).ok() } else { None };
        let more: usize = items.iter().filter_map(shared).map(|n| n.saturating_sub(1)).sum();
        if more > 0 {
            also.push(body("component", copies(more)));
        }
    }
    // The bodies that go with the feature that made the bodies picked, and the copies a Pattern or
    // Mirror takes with it.
    let picked: std::collections::HashSet<String> = match form.what {
        What::Bodies => {
            derive(s, What::Bodies, items).into_iter().filter_map(|x| if let Sel::Body { name } = x { Some(name) } else { None }).collect()
        }
        _ => Default::default(),
    };
    let state = s.model.state();
    let mut made: std::collections::BTreeMap<u64, Vec<&str>> = Default::default();
    for name in texts("deleted_bodies") {
        if let Some(b) = state.body(name).filter(|b| asked.contains(&b.feature) && !picked.contains(name)) {
            made.entry(b.feature).or_default().push(name);
        }
    }
    for (id, names) in made {
        let copied = |f: &solidcraft_engine::doc::Feature| matches!(f.kind, FeatureKind::Pattern { .. } | FeatureKind::Mirror { .. });
        // The bodies of a feature picked itself are no news either, but for a Pattern's or Mirror's.
        let copied = s.doc.feature(id).is_some_and(copied);
        if copied || form.what == What::Bodies {
            also.push(body(
                "body",
                if let [one] = names[..] {
                    one.to_string()
                } else if copied {
                    copies(names.len())
                } else {
                    counted(NAMES[1], names.len())
                },
            ));
        }
    }
    also.extend(
        ids("deleted_features").zip(texts("deleted")).filter(|(id, _)| !asked.contains(id) && !inside(*id)).map(|(id, name)| feature(id, name)),
    );
    for id in ids("deleted_joints") {
        if let Some(j) = s.doc.assembly.joints.iter().find(|j| j.id == id) {
            also.push(joint(&j.name));
        }
    }
    let mut fails: Vec<Row> = ids("would_fail_features").zip(texts("would_fail")).map(|(id, name)| feature(id, name)).collect();
    fails.extend(texts("would_fail_joints").map(joint));
    let images = texts("lost_canvases").map(|name| Row { icon: "canvas", name: name.to_string(), feature: None }).collect();
    Lists { also, fails, images, skipped: texts("skipped").next().map(str::to_string), grown: texts("warnings").map(str::to_string).collect() }
}

/// `count` things called `label` in one row: "3 × Face".
fn counted(label: &str, count: usize) -> String {
    format!("{count} × {}", solidcraft_ui_text::tr_by_id(label))
}

/// The lists of the check the live preview just ran. A Delete Face that takes more than the faces
/// picked names how many; the view marks which.
fn lists_of_preview(app: &SolveApp, form: &Form, items: &[Sel]) -> Lists {
    let mut found = app.preview.report.as_ref().map(|report| lists(app, form, items, report)).unwrap_or_default();
    let grown: usize = app.preview.grown.iter().map(|g| g.faces.len()).sum();
    if form.what == What::Faces && grown > 0 {
        let name = if grown == 1 { solidcraft_ui_text::tr_by_id(NAMES[0]).to_string() } else { counted(NAMES[0], grown) };
        found.also.insert(0, Row { icon: ICONS[0], name, feature: None });
    }
    found
}

/// Whether a delete with this `report` of its trial run does more than was asked for: it takes
/// other features with it, or leaves some failing or an image without its sketch. The window opens
/// for such a one.
pub(crate) fn reaches_further(app: &SolveApp, params: &Value, report: &Value) -> Option<bool> {
    let (picks, _) = picks_of(app, params)?;
    let what = starts_on(&app.session, &picks)?;
    let items = derive(&app.session, what, &picks);
    let form = Form::new(what, (None, Vec::new()), Vec::new());
    let found = lists(app, &form, &items, report);
    // Copies and joints that go with what they belong to are listed, but are no reason to ask.
    let shared = what == What::Components && found.also.first().is_some_and(|row| row.icon == "component");
    Some(!found.fails.is_empty() || !found.images.is_empty() || shared || found.also.iter().any(|row| row.feature.is_some()))
}

/// Go to the icon `to`: its picks are the user's own from before, or what belongs to them there.
fn choose(s: &Session, d: &mut Dialog, to: What) {
    let Some(input) = d.inputs.first_mut() else { return };
    let items = std::mem::take(&mut input.items);
    let Kind::Delete(form) = &mut d.kind else { return };
    if items != form.derived {
        form.base = (Some(form.what), items);
    }
    let next = if form.base.0 == Some(to) { form.base.1.clone() } else { derive(s, to, &form.base.1) };
    form.what = to;
    form.action = None;
    form.with_failing = false;
    (form.lists, form.read, form.checked) = (Lists::default(), None, None);
    form.derived.clone_from(&next);
    *input = to.input();
    input.items = next;
    d.active = 0;
    d.error = None;
}

/// Repeat runs what the window is set to now, where it would run one of the window's commands.
fn repeat_follows(app: &mut SolveApp, form: &Form) {
    let ours = |(id, _): &(String, String)| matches!(id.as_str(), "solid.remove" | "face.delete" | "timeline.delete");
    if !app.last_command.as_ref().is_some_and(ours) {
        return;
    }
    let command = match form.what {
        What::Faces => "face.delete",
        _ if form.removes() => "solid.remove",
        _ => "timeline.delete",
    };
    if let Some(spec) = solidcraft_engine::find_command(command) {
        app.last_command = Some((spec.id.into(), spec.label.into()));
    }
}

/// The feature in the way of the faces picked, when Delete Face was refused over one face.
struct Blocked {
    row: Row,
    body: String,
    face: usize,
    name: String,
}

/// The refusal of the faces picked, as the face in the way.
fn blocked(app: &SolveApp) -> Option<Blocked> {
    app.preview.error.as_ref()?;
    let refused = app.preview.refused.as_ref().filter(|r| r.head == RefusedHead::DeleteFace)?;
    let face = refused.groups.first()?.faces.first()?;
    let made = face.feature.as_ref().and_then(|name| app.session.doc.features.iter().find(|f| f.name == *name));
    let row = match made {
        Some(f) => Row { icon: crate::timeline::icon_of(&f.kind), name: f.name.clone(), feature: None },
        None => Row { icon: ICONS[0], name: solidcraft_ui_text::tr_by_id(NAMES[0]).to_string(), feature: None },
    };
    Some(Blocked { row, body: refused.body.clone(), face: face.face, name: face.name.clone() })
}

/// Whether the window itself says why these faces can't go, so the dialog's error rows don't.
pub(crate) fn says_refusal(app: &SolveApp, d: &Dialog) -> bool {
    matches!(&d.kind, Kind::Delete(form) if form.what == What::Faces) && d.error.is_none() && app.preview.error.is_some()
}

/// What the check of the window as `d` has it now came to: `None` until it is in, and for one the
/// check that is shown was not of (the picks or a choice changed since).
fn answer<'a>(app: &'a SolveApp, d: &Dialog) -> Option<Result<(), &'a str>> {
    let answer = app.preview.answer()?;
    let commands = crate::dialogs::preview_commands(app, d).ok()?;
    app.preview.answers(&commands, app.session.revision).then_some(answer)
}

/// Whether what is picked was checked and can go: the button waits for that, so nothing is deleted
/// before the window has said what else goes.
pub(crate) fn ready(app: &SolveApp, d: &Dialog) -> bool {
    matches!(answer(app, d), Some(Ok(())))
}

/// Why the window `d` can't be answered now (`ui.confirm`): nothing is picked, what is picked can't
/// go, or the lists, which `ui.confirm` reports, aren't those of what is picked.
pub(crate) fn not_yet(app: &SolveApp, d: &Dialog) -> Result<(), String> {
    let Kind::Delete(form) = &d.kind else { return Ok(()) };
    let items = d.inputs.first().map(|i| i.items.as_slice()).unwrap_or_default();
    let asked = command(app, form, items)?;
    if let Some(Err(why)) = answer(app, d) {
        return Err(why.to_string());
    }
    let listed = form.checked.as_ref().is_some_and(|(checked, revision)| *checked == asked && *revision == app.session.revision);
    if listed { Ok(()) } else { Err("the Delete window is still checking what goes with this".into()) }
}

/// The rows of one list, as the shared named rows take them.
fn named<'a>(caption: &'a str, rows: &'a [Row], failing: bool, hovered: &'a mut Option<usize>) -> Accessory<'a> {
    Accessory::Named { caption, items: rows.iter().map(|row| (row.icon, row.name.clone())).collect(), failing, hovered }
}

/// The window's rows.
pub(crate) fn rows(app: &mut SolveApp, d: &mut Dialog, host: &mut impl ToolBody) {
    let Kind::Delete(form) = &d.kind else { return };
    let was = WHATS.iter().position(|w| *w == form.what).unwrap_or(0);
    let mut what = was;
    // The pick row's label changes with the icon: the icons must not move under the pointer.
    host.reserve_labels(&WHATS.map(What::label));
    host.show([Field::choice("delete_what", "ui.select", &mut what, &NAMES).with_icons(&ICONS)]);
    if let Some(to) = WHATS.get(what).filter(|_| what != was) {
        choose(&app.session, d, *to);
        if let Kind::Delete(form) = &d.kind {
            repeat_follows(app, form);
        }
    }
    picks_range(host, d, &app.session, 0..1, PickLayout::Inline);

    let items = d.inputs.first().map(|i| i.items.clone()).unwrap_or_default();
    let refusal = if says_refusal(app, d) { app.preview.error.clone() } else { None };
    let in_the_way = refusal.as_ref().and_then(|_| blocked(app));
    // The lists of the last check stay until the next one is in, so they don't blink while it
    // runs, and are read once for each check.
    let answered = app.preview.answered();
    let checked = if let Kind::Delete(form) = &d.kind {
        if items.is_empty() || matches!(app.preview.answer(), Some(Err(_))) {
            Some((Lists::default(), None, None))
        } else if form.read != answered && ready(app, d) {
            let of = command(app, form, &items).ok().map(|asked| (asked, app.session.revision));
            Some((lists_of_preview(app, form, &items), answered, of))
        } else {
            None
        }
    } else {
        None
    };
    // Remove adds a step at the end of the History, so it breaks nothing; with the History rolled
    // back, features after the marker can still miss a body.
    let at_end = app.session.doc.marker.is_none();
    let Kind::Delete(form) = &mut d.kind else { return };
    if let Some(checked) = checked {
        (form.lists, form.read, form.checked) = checked;
    }

    let fixed = matches!(form.what, What::Faces | What::Features);
    let better = !fixed && !form.removes() && (form.with_failing || !form.lists.fails.is_empty()) && (at_end || form.what == What::Components);
    let refused = [None, fixed.then(|| tr!("delete.only_deleted"))];
    let mut action = usize::from(form.removes());
    let before = action;
    let options = [tr!("ui.delete"), tr!("delete.mode_remove")];
    let mut field = Field::segments("delete_action", "delete.action", &mut action, &options, &["delete:mode:delete", "delete:mode:remove"])
        .with_refused(&refused)
        .with_tick(1, better);
    if better {
        field = field.with_help(tr!("delete.nothing_fails"));
    }
    host.show([field]);
    if action != before && !fixed {
        form.action = Some(action == 1);
        form.with_failing = false;
        (form.lists, form.read, form.checked) = (Lists::default(), None, None);
        repeat_follows(app, form);
    }

    let (mut on_also, mut on_fails, mut on_images, mut on_blocked) = (None, None, None, None);
    let mut with_failing = form.with_failing;
    let blocking = in_the_way.as_ref().map(|b| vec![b.row.clone()]).unwrap_or_default();
    let mut fields = Vec::new();
    if !blocking.is_empty() {
        fields.push(Field::accessory("blocked_by", named("delete.blocked_by", &blocking, true, &mut on_blocked)));
    } else if let Some(why) = &refusal {
        fields.push(Field::content("refused", Content::Error(tr!("delete.gap_open"))).with_help(why));
    }
    if !form.lists.also.is_empty() {
        fields.push(Field::accessory("also_deleted", named("delete.also_deleted", &form.lists.also, false, &mut on_also)));
    }
    if !form.lists.fails.is_empty() {
        fields.push(Field::accessory("will_fail", named("delete.will_fail", &form.lists.fails, true, &mut on_fails)));
    }
    if !form.lists.images.is_empty() {
        fields.push(Field::accessory("lost_canvases", named("delete.lose_sketch", &form.lists.images, true, &mut on_images)));
    }
    if !form.lists.fails.is_empty() || form.with_failing {
        fields.push(Field::toggle("with_failing", "delete.with_failing", &mut with_failing).target("dialog:delete:with_failing"));
    }
    if !fields.is_empty() {
        fields.insert(0, Field::content("delete_divider", Content::Divider));
        host.note(fields);
    }
    form.with_failing = with_failing;
    if form.what == What::Faces {
        host.show([Field::section("delete_face_options", "Options", false, vec![Field::toggle("heal", "ui.delete_face_heal", &mut form.heal)])]);
    }

    // The row under the pointer lights its feature in the view, or the face in the way.
    let lit = on_also.and_then(|i| form.lists.also.get(i)).or_else(|| on_fails.and_then(|i| form.lists.fails.get(i))).and_then(|row| row.feature);
    if lit.is_some() || (form.lit.is_some() && app.viewport.hover_feature == form.lit) {
        app.viewport.hover_feature = lit;
    }
    form.lit = lit;
    if on_blocked.is_some()
        && let Some(b) = in_the_way
        && let Some(face) = crate::dialogs::refused_face_now(app, &b.body, b.face, &b.name)
    {
        crate::refused_part::ring_listed(app, &b.body, face);
    }
}

/// After the window's delete: what was picked is gone from the Browser's picks too, and what the
/// delete left alone is said. The window keeps nothing of it, for the next faces after Apply.
pub(crate) fn applied(app: &mut SolveApp, form: &mut Form) {
    if form.lit.is_some() && app.viewport.hover_feature == form.lit {
        app.viewport.hover_feature = None;
    }
    app.tree.picked_components.clear();
    app.tree.picked_canvases.clear();
    app.tree.picked_joints.clear();
    app.tree.picked_timeline_groups.clear();
    let done = std::mem::take(&mut form.lists);
    let skipped = done.skipped.iter().map(|skipped| format!("deleted; {skipped}"));
    let lines: Vec<String> = skipped.chain(done.grown).collect();
    if !lines.is_empty() {
        app.set_status(lines.join(" "), false);
    }
    form.base = (Some(form.what), Vec::new());
    form.derived.clear();
    (form.read, form.lit, form.checked) = (None, None, None);
}

/// What `ui.confirm` reports while the window is open: the last check's reply, or an empty one
/// before it is in or where the command has none.
pub(crate) fn pending(app: &SolveApp) -> Option<Value> {
    let d = app.dialog.as_ref().filter(|d| matches!(d.kind, Kind::Delete(_)))?;
    let Kind::Delete(form) = &d.kind else { return None };
    let names = |rows: &[Row]| rows.iter().map(|row| row.name.clone()).collect::<Vec<_>>();
    Some(
        json!({ "deleted": names(&form.lists.also), "would_fail": names(&form.lists.fails), "lost_canvases": names(&form.lists.images), "remove": form.removes() }),
    )
}
