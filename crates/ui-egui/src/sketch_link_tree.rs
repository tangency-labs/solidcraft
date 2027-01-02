//! A sketch's projections (links to model geometry) are children of their sketch in the Browser,
//! beside its patterns, and in the History with its "Show sketch contents" on (off by default,
//! T-7454): one row per link naming its source and the placement it reads, its status when it
//! is not current, an eye that hides it, and a menu to edit, update, freeze, remove or break it.
//! A double-click edits it (Edit Link, #29459), as a feature's row opens Edit Feature. The rows
//! read the stored document and run commands.

use serde_json::json;
use solidcraft_engine::Sel;
use solidcraft_engine::sketch::{Link, LinkKind, LinkSource};
use solidcraft_theme::Tokens;

use crate::{
    SolveApp,
    browser::{Row, Spec, node_row},
    context_menu::Target,
    i18n::LocaleNames as _,
    ui_kit::browser::Rows,
};

/// Links a sketch lists: references, not its text or the axes its constraints use.
pub(crate) fn listed(link: &Link) -> bool {
    link.kind != LinkKind::Text && !matches!(link.source, LinkSource::SketchAxis { .. })
}

pub(crate) fn has_links(app: &SolveApp, sketch: u64) -> bool {
    app.session.doc.sketch(sketch).is_ok_and(|sk| sk.links.iter().any(listed))
}

/// A link's source in the interface language. The engine's `describe()` stays English (its text
/// is part of command results and error messages); only this browser/history label is localized.
fn source_label(app: &SolveApp, src: &LinkSource) -> String {
    let locale = solidcraft_ui_text::Locale::for_language(&app.preferences.language);
    let name = |text: &str| locale.given_name(text);
    match src {
        LinkSource::Edge { body, .. } => {
            if body.is_empty() {
                tr!(app, "ui.sketch_link_source.edge_named").to_string()
            } else {
                tr!(app, "ui.sketch_link_source.edge", body = &name(body))
            }
        }
        LinkSource::Face { body, .. } => {
            if body.is_empty() {
                tr!(app, "ui.sketch_link_source.face_named").to_string()
            } else {
                tr!(app, "ui.sketch_link_source.face", body = &name(body))
            }
        }
        LinkSource::Body { body } => name(body),
        LinkSource::FeatureBodies { feature } => name(&app.session.doc.feature_label(*feature)),
        LinkSource::Vertex { body, .. } => {
            if body.is_empty() {
                tr!(app, "ui.sketch_link_source.vertex_named").to_string()
            } else {
                tr!(app, "ui.sketch_link_source.vertex", body = &name(body))
            }
        }
        LinkSource::ViewEdge { body, .. } => {
            if body.is_empty() {
                tr!(app, "ui.sketch_link_source.view_edge_named").to_string()
            } else {
                tr!(app, "ui.sketch_link_source.view_edge", body = &name(body))
            }
        }
        LinkSource::SketchCurve { curve, .. } => tr!(app, "ui.sketch_link_source.sketch_curve", curve = curve),
        LinkSource::SketchPoint { point, .. } => tr!(app, "ui.sketch_link_source.sketch_point", point = point),
        LinkSource::Origin => tr!(app, "ui.sketch_link_source.origin").to_string(),
        // A construction feature, by the name it has now (#28953).
        LinkSource::ConstructionPoint { feature } => {
            let label = app.session.doc.feature_label(*feature);
            tr!(app, "ui.sketch_link_source.construction_point", name = &name(&label))
        }
        LinkSource::ConstructionAxis { feature } => {
            let label = app.session.doc.feature_label(*feature);
            tr!(app, "ui.sketch_link_source.axis", name = &name(&label))
        }
        LinkSource::ConstructionPlane { feature } => {
            let label = app.session.doc.feature_label(*feature);
            tr!(app, "ui.sketch_link_source.plane", name = &name(&label))
        }
        LinkSource::Axis { name: n } => tr!(app, "ui.sketch_link_source.axis", name = &name(n)),
        LinkSource::SketchAxis { name: n } => tr!(app, "ui.sketch_link_source.sketch_axis", name = &name(n)),
        LinkSource::Plane { name: n } => tr!(app, "ui.sketch_link_source.plane", name = &name(n)),
        LinkSource::OnSurface { curve, .. } => tr!(app, "ui.sketch_link_source.on_surface", curve = curve),
        LinkSource::Intersection { a, b } => {
            let a = source_label(app, a);
            let b = source_label(app, b);
            tr!(app, "ui.sketch_link_source.intersection", a = &a, b = &b)
        }
        LinkSource::Spun { body, .. } => {
            if body.is_empty() {
                tr!(app, "ui.sketch_link_source.spun_named").to_string()
            } else {
                tr!(app, "ui.sketch_link_source.spun", body = &name(body))
            }
        }
        LinkSource::Iso { body, .. } => {
            if body.is_empty() {
                tr!(app, "ui.sketch_link_source.iso_named").to_string()
            } else {
                tr!(app, "ui.sketch_link_source.iso", body = &name(body))
            }
        }
        LinkSource::Helix { body, .. } => {
            if body.is_empty() {
                tr!(app, "ui.sketch_link_source.helix_named").to_string()
            } else {
                tr!(app, "ui.sketch_link_source.helix", body = &name(body))
            }
        }
        LinkSource::FaceOffset { body, distance, .. } => {
            let distance = format!("{distance}");
            if body.is_empty() {
                tr!(app, "ui.sketch_link_source.face_offset_named", distance = &distance)
            } else {
                tr!(app, "ui.sketch_link_source.face_offset", body = &name(body), distance = &distance)
            }
        }
        LinkSource::Text { text, .. } => {
            let text: String = text.chars().take(20).collect();
            tr!(app, "ui.sketch_link_source.text", text = &text)
        }
    }
}

/// What a link's row says: its source (its kind too when it is not a projection, which the
/// icon already says) and the placement it reads.
pub(crate) fn label(app: &SolveApp, link: &Link) -> String {
    let what = source_label(app, &link.source);
    let mut label = match link.kind {
        LinkKind::Intersect => format!("{}: {what}", solidcraft_ui_text::tr_label("Intersect")),
        LinkKind::Include => format!("{}: {what}", solidcraft_ui_text::tr_label("Include 3D Geometry")),
        _ => what,
    };
    if let Some(p) = &link.placement
        && !p.source.is_empty()
    {
        label.push_str(&format!(" ({})", solidcraft_engine::doc::project::path_label(&app.session.doc, &p.source)));
    }
    label
}

/// The link's state when it is not simply current: lost (as the model shows it), frozen, or
/// waiting for an uncaptured move. An exploded view's placements are shown, not moves.
pub(crate) fn status(app: &SolveApp, sketch: u64, link: &Link) -> Option<&'static str> {
    let shown = app.session.model.result(sketch).and_then(|r| r.state.sketch(sketch)).and_then(|ss| ss.sketch.link(&link.id).map(|l| l.lost));
    if link.frozen {
        Some("Frozen")
    } else if shown.unwrap_or(link.lost) {
        Some("Lost")
    } else if link.placement.iter().flat_map(|p| p.source.iter().chain(&p.author)).any(|o| app.session.uncaptured_moves().contains_key(o)) {
        Some("Pending")
    } else {
        None
    }
}

/// One projection row of a sketch, as the Browser and the vertical feature history list it.
struct Entry {
    link: String,
    text: String,
    hidden: bool,
    lost: bool,
    selected: bool,
    /// What a click on it selects while its sketch is edited: its curves and points.
    members: Vec<Sel>,
}

fn entries(app: &SolveApp, sketch: u64) -> Vec<Entry> {
    let Ok(sk) = app.session.doc.sketch(sketch) else { return Vec::new() };
    let active = app.session.active_sketch == Some(sketch);
    sk.links
        .iter()
        .filter(|l| listed(l))
        .map(|link| {
            let mut text = label(app, link);
            let state = status(app, sketch, link);
            if let Some(state) = state {
                text.push_str(&format!(" — {}", solidcraft_ui_text::tr_label(state)));
            }
            let curves =
                sk.link_curves(&link.id).into_iter().filter_map(|c| sk.curves.get(c)).map(|c| Sel::SketchCurve { id: c.id.clone(), sketch: None });
            let points = sk.link_points(&link.id).into_iter().filter_map(|p| sk.points.get(p)).map(|p| Sel::SketchPoint { id: p.id.clone() });
            let members: Vec<Sel> = curves.chain(points).collect();
            let selected = active && !members.is_empty() && members.iter().all(|m| app.session.selection.contains(m));
            Entry { link: link.id.clone(), text, hidden: link.hidden, lost: state == Some("Lost"), selected, members }
        })
        .collect()
}

/// The row's look: the eye shows whether the projection is drawn, a lost one is in the error colour.
fn row<'a>(entry: &'a Entry, depth: usize, dim: bool) -> Row<'a> {
    Row {
        depth,
        eye: Some(!entry.hidden),
        icon: "project",
        label: &entry.text,
        // The label is a composed, already-localized description, not a user-given name.
        // Row rendering's name path applies bidi::visual again to RTL text; this label has
        // already been put in display order by the catalog interpolation, so skip it.
        name: false,
        selected: entry.selected,
        dim: dim || entry.hidden,
        color: entry.lost.then_some(Tokens::get().error),
        ..Default::default()
    }
}

/// A projection row's events: the eye shows or hides it, a double-click opens Edit Link, a click
/// selects its members while the sketch is edited (else the sketch), a secondary click opens its
/// menu.
fn act(app: &mut SolveApp, sketch: u64, entry: Entry, (eye, double, clicked, secondary): (bool, bool, bool, Option<egui::Pos2>)) {
    if eye {
        let _ = app.run("sketch.link_visibility", json!({"sketch":sketch,"link":entry.link,"visible":entry.hidden}));
    } else if double {
        crate::sketch_link_edit::open(app, Some(sketch), &entry.link);
    } else if clicked {
        let items = if app.session.active_sketch == Some(sketch) { entry.members } else { vec![Sel::Feature { id: sketch }] };
        crate::browser::let_go_of_picks(app);
        let _ = app.run("select.set", json!({"items":items}));
    }
    if let Some(at) = secondary {
        crate::context_menu::open_for(app, at, Target::SketchLink { sketch, link: entry.link });
    }
}

/// The projections under their sketch in the Browser, beside its patterns. `dim`: the sketch is
/// hidden (or a placement above it), so its projections fade with it.
/// `occurrence`: the placement the sketch is listed under, so a sketch placed twice has a row key
/// per placement.
pub(crate) fn browser_rows(app: &mut SolveApp, rows: &mut Rows<'_>, sketch: u64, depth: usize, occurrence: Option<(u64, &[u64])>, dim: bool) {
    let entries = entries(app, sketch);
    let key = |entry: &Entry| format!("sketch-link:{sketch}:{}:{}", crate::sketch_group_tree::placement_key(occurrence), entry.link);
    let range: Vec<(String, Vec<Sel>)> = entries.iter().map(|e| (key(e), e.members.clone())).collect();
    for entry in entries {
        let key = key(&entry);
        let spec = Spec { key: &key, item: true, class: crate::browser::class::SKETCH_LINK, ..Default::default() };
        let hit = node_row(rows, spec, row(&entry, depth, dim));
        if let Some(rect) = hit.rect {
            crate::scenario::publish_handle(&format!("browser:sketch-link:{sketch}:{}", entry.link), rect.center());
        }
        let ranged = hit.clicked && crate::sketch_group_tree::select_range(app, sketch, hit.how.as_ref(), &range);
        act(app, sketch, entry, (hit.eye, hit.double, hit.clicked && !ranged, hit.secondary));
    }
}

/// The projections under their sketch in the vertical feature history, with its "Show sketch
/// contents" on.
pub(crate) fn rows(app: &mut SolveApp, ui: &mut egui::Ui, sketch: u64, depth: usize, scope: &str, dim: bool) {
    for entry in entries(app, sketch) {
        let response = crate::ui_kit::tree_row(ui, ui.scope_id().with(("sketch_link", sketch, &entry.link)), &row(&entry, depth, dim));
        if let Some(rect) = response.rect {
            crate::scenario::publish_handle(&format!("{scope}:sketch-link:{sketch}:{}", entry.link), rect.center());
        }
        act(app, sketch, entry, (response.eye, response.double, response.clicked, response.secondary));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenario::Harness;

    /// Part A (a holed plate) placed twice, A:2 at x = 100; a root sketch projecting A:2's top
    /// face and one of its edges. Returns (harness, sketch, face link, edge link, A:2).
    fn harness() -> (Harness, u64, String, String, u64) {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.ui.show_browser = true;
        let a1 = h.app.run("component.create", json!({"name":"A"})).unwrap()["occurrence"].as_u64().unwrap();
        h.app.run("solid.box", json!({"length":40,"width":40,"height":10,"body_name":"Plate"})).unwrap();
        h.app.run("solid.cylinder", json!({"radius":5,"height":10,"base":[20,20,0],"operation":"cut","targets":["Plate"]})).unwrap();
        let a2 = h.app.run("occurrence.copy", json!({"occurrence":a1})).unwrap()["occurrence"].as_u64().unwrap();
        h.app.run("occurrence.move", json!({"occurrence":a2,"translate":[100,0,0]})).unwrap();
        h.app.run("component.activate", json!({"component":0})).unwrap();
        h.app.run("sketch.create", json!({"plane":"XY","offset":20,"name":"Receiver"})).unwrap();
        let sketch = h.app.session.active_sketch.unwrap();
        // The edge first: projected after the face, it would already be in the sketch.
        let edge = h.app.run("sketch.project", json!({"refs":[{"edge":[110,0,10],"body":"Plate (A:2)"}]})).unwrap();
        let face = h.app.run("sketch.project", json!({"refs":[{"face":[105,5,10],"body":"Plate (A:2)"}]})).unwrap();
        h.app.finish_sketch();
        h.frames(6);
        let link = |v: &serde_json::Value| v["links"][0]["link"].as_str().unwrap().to_string();
        (h, sketch, link(&face), link(&edge), a2)
    }

    #[test]
    fn source_labels_follow_the_interface_language() {
        let (mut h, sketch, face, _, _) = harness();
        let sk = h.app.session.doc.sketch(sketch).unwrap();
        let face_link = sk.link(&face).unwrap().clone();
        assert_eq!(label(&h.app, &face_link), "Face of Plate (A:2)");
        let sketch_curve = solidcraft_engine::sketch::Link {
            id: "l_c4".into(),
            source: LinkSource::SketchCurve { sketch: 0, curve: "c4".into() },
            placement: None,
            ..face_link.clone()
        };
        assert_eq!(label(&h.app, &sketch_curve), "Sketch curve c4");

        // Capitalisation belongs to the translated wording, not to a body name someone typed.
        let mut lowercase_body = face_link.clone();
        lowercase_body.placement = None;
        if let LinkSource::Face { body, .. } = &mut lowercase_body.source {
            *body = "plate".into();
        }
        assert_eq!(label(&h.app, &lowercase_body), "Face of plate");

        let mut default_body = face_link.clone();
        default_body.placement = None;
        if let LinkSource::Face { body, .. } = &mut default_body.source {
            *body = "Body1".into();
        }
        assert_eq!(label(&h.app, &default_body), "Face of Body1");

        h.app.preferences.language = "zh".into();
        let _scope = solidcraft_ui_text::scope("zh");
        assert_eq!(label(&h.app, &face_link), "Plate 的面 (A:2)");
        assert_eq!(label(&h.app, &sketch_curve), "草图曲线 c4");
        assert_eq!(label(&h.app, &lowercase_body), "plate 的面");
        assert_eq!(label(&h.app, &default_body), "实体1 的面");
    }

    #[test]
    fn projection_inputs_take_the_strict_default_and_explicit_inputs_win() {
        for policy in [None, Some(false), Some(true)] {
            let mut h = Harness::new();
            h.app.home.open = false;
            let a = h.app.run("component.create", json!({"name":"A"})).unwrap();
            let a1 = a["occurrence"].as_u64().unwrap();
            let source = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
            h.app.run("sketch.line", json!({"points":[[2,0],[8,0]],"ids":["source"]})).unwrap();
            h.app.run("sketch.finish", json!({})).unwrap();
            let a2 = h.app.run("occurrence.copy", json!({"occurrence":a1})).unwrap()["occurrence"].as_u64().unwrap();
            h.app.run("occurrence.move", json!({"occurrence":a2,"translate":[50,0,0]})).unwrap();
            h.app.run("component.activate", json!({"component":0})).unwrap();
            h.app.run("component.create", json!({"name":"B"})).unwrap();
            let receiver = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
            let mut params = json!({"refs":[{"sketch":source,"curve":"source"}]});
            if let Some(policy) = policy {
                params["strict_occurrence_references"] = json!(policy);
            }
            if policy == Some(true) {
                // An explicit picked copy always wins over the default displayed placement.
                params["refs"][0]["path"] = json!([a2]);
            }
            // Through the control channel: engine.execute routes through the app's
            // command funnel, so the omitted policy is injected on that path too.
            let r = h.call("engine.execute", json!({"command":"sketch.project","params":params}))["result"].clone();
            let link = r["links"][0]["link"].as_str().unwrap();
            let expected = match policy {
                // The explicit picked copy wins.
                Some(true) => Some(vec![a2]),
                // The lenient policy keeps main's ordinary link, without a path.
                Some(false) => None,
                // The workflow's default: strict, reading the displayed copy.
                None => Some(vec![a1]),
            };
            let stored = h.app.session.doc.sketch(receiver).unwrap().link(link).unwrap();
            assert_eq!(stored.placement.as_ref().map(|p| p.source.clone()), expected);
            h.app.run("sketch.finish", json!({})).unwrap();
            let mut reopened = solidcraft_engine::Session::default();
            reopened.doc = solidcraft_engine::doc::format::read(&h.app.session.doc.to_json()).unwrap().into();
            reopened.refresh();
            let st = reopened.model.state();
            let l = st.sketch(receiver).unwrap().sketch.link(link).unwrap();
            assert_eq!(l.placement.as_ref().map(|p| p.source.clone()), expected);
            assert!(!l.lost);
        }
    }

    #[test]
    fn partial_projection_delete_preserves_the_link_through_confirmation_and_reopen() {
        let (mut h, sketch, face, _, _) = harness();
        h.app.apply_off_thread = None;
        // Extrusion needs the complete projected perimeter. Deleting a side makes the
        // downstream extrusion fail. Include an independent sketch in the delete so this
        // remains a history-wide check with confirmation; sketch-only deletes defer
        // that failure to Finish Sketch. The face around the hole is picked: left to the
        // default, the extrusion would follow the sketch to the hole's disc (#33362).
        h.app
            .run("solid.extrude", json!({"sketch":sketch,"distance":5,"operation":"new","body_name":"Receiver solid","profiles":[{"point":[105,5]}]}))
            .unwrap();
        let spare = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("sketch.edit", json!({"sketch":sketch})).unwrap();
        let sk = h.app.session.doc.sketch(sketch).unwrap();
        let victim =
            sk.link_curves(&face).into_iter().find(|c| matches!(sk.curves[*c].kind, solidcraft_engine::sketch::CurveKind::Line { .. })).unwrap();
        let victim = sk.curves[victim].id.clone();
        let before = h.app.session.doc.to_json();
        crate::delete::request(&mut h.app, json!({"items":[{"type":"sketch_curve","id":victim},{"type":"feature","id":spare}]}));
        let pending = h.app.menu.confirm.as_ref().expect("the extrusion depends on this closed boundary");
        assert_eq!(pending.params["preserve_projection_link"], true, "Delete preserves the rest of the projection");
        assert_eq!(h.app.session.doc.to_json(), before, "the dry-run changes nothing");
        assert!(crate::delete::confirm(&mut h.app, true));
        assert!(h.app.session.doc.feature(spare).is_none(), "the structural item is deleted too");
        let sk = h.app.session.doc.sketch(sketch).unwrap();
        assert!(sk.curve_index(&victim).is_none());
        assert!(sk.link(&face).is_some(), "the remaining projection stays linked");
        let mut reopened = solidcraft_engine::Session::default();
        reopened.doc = solidcraft_engine::doc::format::read(&h.app.session.doc.to_json()).unwrap().into();
        reopened.refresh();
        assert!(reopened.doc.sketch(sketch).unwrap().link(&face).is_some());
        assert!(reopened.doc.sketch(sketch).unwrap().curve_index(&victim).is_none());
    }

    #[test]
    fn direct_ui_delete_honours_explicit_preservation() {
        for policy in [None, Some(false), Some(true)] {
            let (mut h, sketch, face, _, _) = harness();
            h.app.run("sketch.edit", json!({"sketch":sketch})).unwrap();
            let sk = h.app.session.doc.sketch(sketch).unwrap();
            let victim =
                sk.link_curves(&face).into_iter().find(|c| matches!(sk.curves[*c].kind, solidcraft_engine::sketch::CurveKind::Line { .. })).unwrap();
            let mut p = json!({"entities":[sk.curves[victim].id]});
            if let Some(policy) = policy {
                p["preserve_projection_link"] = json!(policy);
            }
            h.app.run("sketch.delete", p).unwrap();
            assert_eq!(h.app.session.doc.sketch(sketch).unwrap().link(&face).is_some(), policy.unwrap_or(true));
        }
    }

    /// T-7454 (owner): by default a sketch's projections are listed under it in the Browser, not
    /// in the History. A sketch whose only children are projections has no fold in the History;
    /// one with a pattern folds there for the pattern alone.
    #[test]
    fn projection_rows_show_in_the_browser_and_not_in_the_history_by_default() {
        for left_history in [false, true] {
            for with_pattern in [false, true] {
                let (mut h, sketch, face, edge, _) = harness();
                h.app.run("view.history_layout", json!({"dock":if left_history { "left" } else { "bottom" }})).unwrap();
                let pattern = with_pattern.then(|| {
                    h.app.edit_sketch(sketch);
                    h.app.run("sketch.line", json!({"points":[[0,60],[10,60]],"ids":["source"],"connect":false,"infer":false})).unwrap();
                    let made = h.app.run("sketch.pattern.rectangular", json!({"entities":["source"],"count":2,"spacing":20})).unwrap();
                    h.app.finish_sketch();
                    made["pattern"].as_str().unwrap().to_string()
                });
                let before = serde_json::to_value(h.app.session.doc.sketch(sketch).unwrap()).unwrap();
                h.frames(6);
                let case = format!("left_history={left_history}, pattern={with_pattern}");
                assert!(crate::scenario::handle_at("row:Receiver").is_some(), "browser sketch remains visible: {case}");
                // The Browser keeps its projection rows, so its sketch row folds, pattern or not.
                assert!(crate::scenario::handle_at("fold:Receiver").is_some(), "browser fold: {case}");
                for link in [&face, &edge] {
                    let handle = format!("browser:sketch-link:{sketch}:{link}");
                    assert!(crate::scenario::handle_at(&handle).is_some(), "{handle}: {case}");
                }
                if left_history {
                    assert!(crate::scenario::rect_of("history:feature:Receiver").is_some(), "history sketch remains visible: {case}");
                    assert_eq!(
                        crate::scenario::handle_at("timeline-sketch-fold:Receiver").is_some(),
                        with_pattern,
                        "history fold only for the pattern: {case}"
                    );
                    if let Some(pattern) = &pattern {
                        assert!(crate::scenario::handle_at(&format!("timeline:sketch-pattern:{sketch}:{pattern}")).is_some(), "{case}");
                    }
                }
                // No History row for a projection, docked left or not.
                for link in [&face, &edge] {
                    let handle = format!("timeline:sketch-link:{sketch}:{link}");
                    assert!(crate::scenario::handle_at(&handle).is_none(), "{handle} must not be in the History: {case}");
                }
                if let Some(pattern) = &pattern {
                    assert!(crate::scenario::handle_at(&format!("browser:sketch-pattern:{sketch}:{pattern}")).is_some(), "{case}");
                }
                assert_eq!(serde_json::to_value(h.app.session.doc.sketch(sketch).unwrap()).unwrap(), before, "display changes no geometry");
            }
        }
    }

    /// T-7454: the History list's ⋯ menu row "Show sketch contents" (off by default) lists the
    /// projections under their sketch, with its fold, as before; a second click takes them away.
    #[test]
    fn the_history_menu_option_lists_projections_under_their_sketch() {
        use solidcraft_engine::panels::{ControlId, InstanceId};
        let (mut h, sketch, face, edge, _) = harness();
        h.app.run("view.history_layout", json!({"dock":"left"})).unwrap();
        h.frames(6);
        assert!(!h.app.preferences.history_sketch_contents, "off by default");
        let toggle = |h: &mut Harness| {
            h.app.panel_content_action(&InstanceId::new("history").unwrap(), &ControlId::new("sketch-contents").unwrap()).unwrap();
            h.frames(6);
        };
        let shown = || [&face, &edge].map(|link| crate::scenario::handle_at(&format!("timeline:sketch-link:{sketch}:{link}")).is_some());
        assert_eq!(shown(), [false, false]);
        assert!(crate::scenario::handle_at("timeline-sketch-fold:Receiver").is_none());

        toggle(&mut h);
        assert!(h.app.preferences.history_sketch_contents, "the menu row turns the option on");
        assert!(crate::scenario::handle_at("timeline-sketch-fold:Receiver").is_some(), "the sketch folds again");
        assert_eq!(shown(), [true, true], "and lists its projections, open by default");
        for link in [&face, &edge] {
            assert!(crate::scenario::handle_at(&format!("browser:sketch-link:{sketch}:{link}")).is_some(), "the Browser keeps its rows");
        }

        toggle(&mut h);
        assert!(!h.app.preferences.history_sketch_contents, "a second click turns it off");
        assert_eq!(shown(), [false, false]);
        assert!(crate::scenario::handle_at("timeline-sketch-fold:Receiver").is_none());
    }

    #[test]
    fn projection_rows_do_not_change_the_constraint_command_policy() {
        let (mut h, sketch, _, edge, _) = harness();
        h.app.edit_sketch(sketch);
        let sk = h.app.session.doc.sketch(sketch).unwrap();
        let curves = sk.link_curves(&edge);
        assert_eq!(curves.len(), 1, "the projected edge is one horizontal line");
        let line = sk.curves[curves[0]].id.clone();
        let count = sk.constraints.len();
        let result = h.call("engine.execute", json!({"command":"sketch.constraint.horizontal_vertical","params":{"line":line,"mode":"horizontal"}}));
        assert_eq!(result["ok"], true, "{result}");
        assert_eq!(result["result"]["redundant"], true, "{result}");
        assert_eq!(h.app.session.doc.sketch(sketch).unwrap().constraints.len(), count + 1);
        let before = serde_json::to_value(h.app.session.doc.sketch(sketch).unwrap()).unwrap();
        for params in [json!({"line":line,"mode":"horizontal","if_redundant":"refuse"}), json!({"line":line,"mode":"vertical"})] {
            let result = h.call("engine.execute", json!({"command":"sketch.constraint.horizontal_vertical","params":params}));
            assert_eq!(result["ok"], false, "{result}");
            assert_eq!(serde_json::to_value(h.app.session.doc.sketch(sketch).unwrap()).unwrap(), before);
        }
    }

    #[test]
    fn projections_are_listed_under_their_sketch_with_their_placement() {
        let (h, sketch, face, edge, _) = harness();
        let parent = crate::scenario::handle_at("row:Receiver").unwrap();
        for link in [&face, &edge] {
            let row = crate::scenario::handle_at(&format!("browser:sketch-link:{sketch}:{link}")).unwrap();
            assert!(row.y > parent.y, "projections belong below their sketch");
        }
        let sk = h.app.session.doc.sketch(sketch).unwrap();
        assert!(label(&h.app, sk.link(&face).unwrap()).ends_with("(A:2)"));
        assert_eq!(status(&h.app, sketch, sk.link(&face).unwrap()), None);
    }

    #[test]
    fn the_eye_hides_a_projection_without_touching_the_sketch() {
        let (mut h, sketch, face, _, _) = harness();
        let profiles = h.app.session.model.state().sketch(sketch).unwrap().profiles.len();
        let text = label(&h.app, h.app.session.doc.sketch(sketch).unwrap().link(&face).unwrap());
        h.step(&json!({"click":{"handle":format!("eye:{text}")}})).unwrap();
        h.frames(3);
        assert!(h.app.session.doc.sketch(sketch).unwrap().link(&face).unwrap().hidden);
        assert_eq!(h.app.session.model.state().sketch(sketch).unwrap().profiles.len(), profiles, "visibility only");
        h.step(&json!({"click":{"handle":format!("eye:{text}")}})).unwrap();
        h.frames(3);
        assert!(!h.app.session.doc.sketch(sketch).unwrap().link(&face).unwrap().hidden);
    }

    #[test]
    fn a_lost_source_is_marked_and_the_menu_manages_the_projection() {
        let (mut h, sketch, face, edge, a2) = harness();
        let target = Target::SketchLink { sketch, link: face.clone() };
        let ids: Vec<String> = crate::context_menu::items(&h.app, &target).into_iter().map(|i| i.id).collect();
        for id in ["sketch.update_references", "sketch.freeze_link", "sketch.link_visibility", "sketch.remove_link", "sketch.break_link"] {
            assert!(ids.iter().any(|x| x == id), "{id} in {ids:?}");
        }
        h.app.run("selection.delete", json!({"items":[{"type":"occurrence","path":[a2]}]})).unwrap();
        h.frames(3);
        let sk = h.app.session.doc.sketch(sketch).unwrap();
        assert_eq!(status(&h.app, sketch, sk.link(&face).unwrap()), Some("Lost"));
        // Remove from the menu: the projection's row goes, the other stays.
        let remove = crate::context_menu::items(&h.app, &target).into_iter().find(|i| i.id == "sketch.remove_link").unwrap();
        assert!(remove.enabled);
        h.app.run(&remove.id, remove.params.clone().unwrap()).unwrap();
        h.frames(3);
        assert!(crate::scenario::handle_at(&format!("browser:sketch-link:{sketch}:{face}")).is_none());
        assert!(crate::scenario::handle_at(&format!("browser:sketch-link:{sketch}:{edge}")).is_some());
        h.app.run("edit.undo", json!({})).unwrap();
        h.frames(3);
        assert!(crate::scenario::handle_at(&format!("browser:sketch-link:{sketch}:{face}")).is_some());
    }

    #[test]
    fn a_lost_projection_is_repaired_by_picking_its_new_source() {
        for another_copy in [false, true] {
            let (mut h, sketch, face, _, a2) = harness();
            let component = h.app.session.doc.occurrences.iter().find(|o| o.id == a2).unwrap().component;
            let a1 = h.app.session.doc.occurrences.iter().find(|o| o.component == component && o.id != a2).unwrap().id;
            let sk = h.app.session.doc.sketch(sketch).unwrap();
            let ids: Vec<String> = sk.link_curves(&face).iter().map(|c| sk.curves[*c].id.clone()).collect();
            h.app.run("selection.delete", json!({"items":[{"type":"occurrence","path":[a2]}]})).unwrap();
            if another_copy {
                let a3 = h.app.run("occurrence.copy", json!({"occurrence":a1})).unwrap()["occurrence"].as_u64().unwrap();
                h.app.run("occurrence.move", json!({"occurrence":a3,"translate":[0,100,0]})).unwrap();
            }
            h.app.edit_sketch(sketch);
            h.frames(3);
            let target = Target::SketchLink { sketch, link: face.clone() };
            let edit =
                crate::context_menu::items(&h.app, &target).into_iter().find(|i| i.id == "ui.editSketchLink").expect("a lost link offers Edit Link");
            assert!(edit.enabled);
            crate::context_menu::run_item(&mut h.app, &edit, egui::Pos2::ZERO);
            assert_editing(&h, &face, true);
            // A:1's top face, the same shape as the one that went.
            pick_and_ok(&mut h, json!([5, 5, 10]));
            let sk = h.app.session.doc.sketch(sketch).unwrap();
            assert_eq!(status(&h.app, sketch, sk.link(&face).unwrap()), None, "{:?}", h.app.status);
            if another_copy {
                assert_eq!(sk.link(&face).unwrap().placement.as_ref().unwrap().source, vec![a1], "it follows the picked A:1");
                assert!(label(&h.app, sk.link(&face).unwrap()).ends_with("(A:1)"));
            } else {
                assert!(sk.link(&face).unwrap().placement.is_none(), "a single remaining placement uses an ordinary link");
                assert_eq!(label(&h.app, sk.link(&face).unwrap()), "Face of Plate", "the ordinary source has no occurrence suffix");
            }
            let now: Vec<String> = sk.link_curves(&face).iter().map(|c| sk.curves[*c].id.clone()).collect();
            assert_eq!(now, ids, "repair keeps the projected curve identities");
            assert!(h.app.dialog.is_none(), "the dialog closes once repaired");
        }
    }

    /// Edit Link's dialog is open on `link`: the Project dialog with one pick for the new source,
    /// and a line saying what the link follows now or that its source is lost.
    fn assert_editing(h: &Harness, link: &str, lost: bool) {
        let d = h.app.dialog.as_ref().expect("Edit Link opens the dialog that made the link");
        assert!(matches!(&d.kind, crate::dialogs::Kind::SketchProject { edit: Some(l), .. } if l == link), "{:?}", d.kind);
        assert!(d.inputs.iter().all(|i| !i.multi && i.items.is_empty()), "one new source, nothing picked yet");
        let (_, shown_lost) = crate::sketch_link_edit::source_text(&h.app, link).unwrap();
        assert_eq!(shown_lost, lost);
    }

    /// Pick the model at `world` into the open dialog and press OK. The origin is hidden: the
    /// Project dialog would take the XY plane behind the face.
    fn pick_and_ok(h: &mut Harness, world: serde_json::Value) {
        h.app.set_origin_shown(false);
        h.settle();
        h.app.cam.target = cad_values::Vec3::new(20.0, 20.0, 10.0);
        h.app.cam.distance = 200.0;
        let at = h.call("ui.at", json!({ "world": world }))["result"].clone();
        h.step(&json!({ "click": at })).unwrap();
        h.frames(2);
        assert_eq!(h.app.dialog.as_ref().map(|d| d.inputs[0].items.len()), Some(1), "the pick is the new source");
        h.step(&json!({"widget": "OK"})).unwrap();
        for _ in 0..200 {
            if h.app.dialog.is_none() {
                break;
            }
            h.frames(1);
        }
        h.frames(3);
    }

    /// Edit Link (#29459), as Edit Feature for a feature: a current projection's menu entry, a
    /// double-click on its row and a double-click on one of its curves all open the Project dialog
    /// again, the sketch first. Picking A:1's top face keeps the projected curves' ids. Picking an
    /// edge instead can't keep a constraint on the face's hole, and the status says so.
    #[test]
    fn edit_link_gives_a_current_projection_a_new_source() {
        use solidcraft_engine::sketch::CurveKind;
        #[derive(Clone, Copy, Debug, PartialEq)]
        enum From {
            Menu,
            Row,
            Curve,
        }
        for (from, to_edge) in [(From::Menu, false), (From::Row, false), (From::Curve, false), (From::Menu, true)] {
            let (mut h, sketch, face, _, a2) = harness();
            let component = h.app.session.doc.occurrences.iter().find(|o| o.id == a2).unwrap().component;
            let a1 = h.app.session.doc.occurrences.iter().find(|o| o.component == component && o.id != a2).unwrap().id;
            if to_edge {
                h.app.edit_sketch(sketch);
                let sk = h.app.session.doc.sketch(sketch).unwrap();
                let rim =
                    sk.link_curves(&face).into_iter().map(|c| &sk.curves[c]).find(|c| matches!(c.kind, CurveKind::Circle { .. })).unwrap().id.clone();
                let own = h.app.run("sketch.circle.center", json!({"center":[126,26],"radius":2})).unwrap()["created"]["curves"][0]
                    .as_str()
                    .unwrap()
                    .to_string();
                h.app.run("sketch.constraint.concentric", json!({"a":own,"b":rim})).unwrap();
                h.app.finish_sketch();
                h.frames(3);
            }
            let sk = h.app.session.doc.sketch(sketch).unwrap();
            let ids: Vec<String> = sk.link_curves(&face).iter().map(|c| sk.curves[*c].id.clone()).collect();
            assert_eq!(h.app.session.active_sketch, None);
            match from {
                From::Menu => {
                    let target = Target::SketchLink { sketch, link: face.clone() };
                    let item = crate::context_menu::items(&h.app, &target)
                        .into_iter()
                        .find(|i| i.id == "ui.editSketchLink")
                        .expect("a current link offers Edit Link");
                    assert_eq!(item.label, "ui.edit_link");
                    assert!(item.enabled, "the menu opens the sketch itself");
                    crate::context_menu::run_item(&mut h.app, &item, egui::Pos2::ZERO);
                }
                From::Row => {
                    let at = crate::scenario::handle_at(&format!("browser:sketch-link:{sketch}:{face}")).expect("the projection's row");
                    h.call("ui.click", json!({"x":at.x,"y":at.y,"double":true}));
                    h.frames(2);
                }
                From::Curve => {
                    h.app.edit_sketch(sketch);
                    h.settle();
                    h.app.cam.target = cad_values::Vec3::new(120.0, 20.0, 20.0);
                    h.app.cam.distance = 150.0;
                    h.frames(2);
                    // The hole's rim, which only the face's projection has.
                    h.step(&json!({"click":{"world":[125, 20, 20]},"double":true})).unwrap();
                    h.frames(2);
                }
            }
            assert_eq!(h.app.session.active_sketch, Some(sketch), "{from:?}: the sketch opens");
            assert!(h.app.dialog.is_some(), "{from:?}: Edit Link opens");
            assert_editing(&h, &face, false);
            // A:1's top face, the same shape; or its front top edge.
            pick_and_ok(&mut h, if to_edge { json!([20, 0, 10]) } else { json!([5, 5, 10]) });
            assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().map(|d| &d.error));
            let sk = h.app.session.doc.sketch(sketch).unwrap();
            let link = sk.link(&face).unwrap();
            assert_eq!(status(&h.app, sketch, link), None, "{:?}", h.app.status);
            assert_eq!(link.kind, solidcraft_engine::sketch::LinkKind::Project, "the link keeps its kind");
            assert_eq!(link.placement.as_ref().unwrap().source, vec![a1], "it follows the picked A:1");
            let said = h.app.status.as_ref().map(|s| s.0.clone());
            if to_edge {
                assert!(matches!(link.source, LinkSource::Edge { .. }), "{:?}", link.source);
                assert_eq!(said.as_deref(), Some(tr!("sketch.link_source_changed_dropped", count = "1").as_str()));
            } else {
                let now: Vec<String> = sk.link_curves(&face).iter().map(|c| sk.curves[*c].id.clone()).collect();
                assert_eq!(now, ids, "the projected curves keep their ids");
                assert_eq!(said.as_deref(), Some(tr!("sketch.link_source_changed")));
            }
        }
    }

    /// Edit Link's new source in a sketch whose component is placed twice is named in the copy the
    /// view shows, as Project names it: without it the engine can't tell the copies apart.
    #[test]
    fn edit_link_names_the_shown_copy_of_a_twice_placed_sketch() {
        let mut h = Harness::new();
        h.app.home.open = false;
        let a1 = h.app.run("component.create", json!({"name":"A"})).unwrap()["occurrence"].as_u64().unwrap();
        let source = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
        h.app.run("sketch.line", json!({"points":[[2,0],[8,0]],"ids":["first"]})).unwrap();
        h.app.run("sketch.line", json!({"points":[[2,5],[8,5]],"ids":["second"]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        let a2 = h.app.run("occurrence.copy", json!({"occurrence":a1})).unwrap()["occurrence"].as_u64().unwrap();
        h.app.run("occurrence.move", json!({"occurrence":a2,"translate":[50,0,0]})).unwrap();
        h.app.run("component.activate", json!({"component":0})).unwrap();
        h.app.run("component.create", json!({"name":"B"})).unwrap();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        let r = h.call("engine.execute", json!({"command":"sketch.project","params":{"refs":[{"sketch":source,"curve":"first"}]}}))["result"].clone();
        let link = r["links"][0]["link"].as_str().unwrap().to_string();
        let picked = json!({"sketch": source, "curve": "second"});
        let cmds = crate::sketch_link_edit::commands(&h.app, &link, &[picked], true).unwrap();
        assert_eq!(cmds[0].1["ref"]["path"], json!([a1]), "{:?}", cmds[0].1);
        h.app.run(&cmds[0].0, cmds[0].1.clone()).unwrap();
        let receiver = h.app.session.active_sketch.unwrap();
        let stored = h.app.session.doc.sketch(receiver).unwrap().link(&link).unwrap();
        assert_eq!(stored.placement.as_ref().map(|p| p.source.clone()), Some(vec![a1]));
    }

    /// Edit Link takes a whole feature too, as Project does: the link then follows that feature's
    /// bodies.
    #[test]
    fn edit_link_takes_a_feature_as_the_new_source() {
        let mut h = Harness::new();
        h.app.home.open = false;
        let size = |x: i32| json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0]});
        h.app.run("solid.box", size(0)).unwrap();
        let other = h.app.run("solid.box", size(40)).unwrap()["feature"].as_u64().unwrap();
        let sketch = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
        let r = h.app.run("sketch.project", json!({"refs":[{"edge":[5, 0, 10]}]})).unwrap();
        let link = r["links"][0]["link"].as_str().unwrap().to_string();
        let refs = crate::tools::projection_preselection(&h.app.session.doc, &[solidcraft_engine::Sel::Feature { id: other }]).unwrap();
        for (cmd, params) in crate::sketch_link_edit::commands(&h.app, &link, &refs, true).unwrap() {
            h.app.run(&cmd, params).unwrap();
        }
        let sk = h.app.session.doc.sketch(sketch).unwrap();
        let now = sk.link(&link).unwrap();
        assert!(matches!(now.source, LinkSource::FeatureBodies { feature } if feature == other), "{:?}", now.source);
        assert!(!now.lost && !sk.link_curves(&link).is_empty(), "the feature's outline is in the sketch");
    }

    /// Edit Link on included 3D geometry, which has no dialog, starts its pick in the model. OK on the Project dialog with
    /// Construction switched on turns the link's curves to construction, also when the new source
    /// (an edge for a face with a hole) drops some of them.
    #[test]
    fn edit_link_picks_included_geometry_and_keeps_the_dialog_switches() {
        let (mut h, sketch, face, _, _) = harness();
        h.app.edit_sketch(sketch);
        let included = h.app.run("sketch.include_3d", json!({"refs":[{"edge":[20,40,10],"body":"Plate (A:1)"}]})).unwrap()["links"][0]["link"]
            .as_str()
            .unwrap()
            .to_string();
        h.frames(3);
        let target = Target::SketchLink { sketch, link: included.clone() };
        let item = crate::context_menu::items(&h.app, &target)
            .into_iter()
            .find(|i| i.id == "ui.editSketchLink")
            .expect("included geometry offers Edit Link");
        crate::context_menu::run_item(&mut h.app, &item, egui::Pos2::ZERO);
        assert!(h.app.dialog.is_none());
        assert_eq!(h.app.tool.as_ref().map(|t| t.cmd), Some("sketch.repair_link"));
        assert_eq!(crate::sketch_tools::hint("sketch.repair_link").as_deref(), Some(tr!("sketch.hint.edit_link")));
        h.app.tool = None;

        crate::sketch_link_edit::open(&mut h.app, Some(sketch), &face);
        if let Some(crate::dialogs::Kind::SketchProject { construction, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            assert!(!*construction, "Construction shows the curves as they are");
            *construction = true;
        }
        let before = h.app.session.doc.sketch(sketch).unwrap().link_curves(&face).len();
        // A:1's front top edge: one line for the face's five curves.
        pick_and_ok(&mut h, json!([20, 0, 10]));
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().map(|d| &d.error));
        let sk = h.app.session.doc.sketch(sketch).unwrap();
        let now = sk.link_curves(&face);
        assert!(now.len() < before, "the edge drops curves: {before} -> {}", now.len());
        assert!(now.into_iter().all(|c| sk.curves[c].construction), "the curves are construction now");
        assert!(sk.link(&face).is_some(), "Link stays on: the link stays");
    }
}
