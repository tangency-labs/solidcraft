use cad_geom::det::DetMath;
use solidcraft_geom::prelude::*;
use std::collections::BTreeSet;
use std::sync::Arc;

use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_geom::cell::Projection;
use solidcraft_geom::drawing_sheet::{self, Orientation, PaperSize};
use solidcraft_geom::drawing_view::NamedView;
use solidcraft_geom::paper::line::LineGroup;

use super::*;
use crate::drawing::cutting_line::{ArrowSide, CuttingLine, SectionKind};
use crate::drawing::{Excluded, Sheet, Source, english};
use crate::drawing_view::{Exploded, JointPose, OccurrencePaths, Pose, StudyStep, ViewConfiguration};
use crate::format::DRAWING;
use crate::ids::IdSource;

const SEED: u64 = 4816;

/// A drawing of one design on one A3 sheet, its front view at 1:2 centred at (150, 150), and the
/// id source that made it.
fn front() -> (Drawing, IdSource, u64) {
    let mut id_source = IdSource::seeded(SEED);
    let a3 = drawing_sheet::Sheet::standard(PaperSize::A3, Orientation::Landscape);
    let mut d = Drawing::new("Plate", "en", "Sheet 1", a3, None, &BTreeSet::new(), &mut id_source).unwrap();
    let source = d.allocate_id(&mut id_source).unwrap();
    d.sources.push(Source { id: source, path: None });
    let front = ViewKind::Base { source, view: ViewDirection::Named(NamedView::Front) };
    let id = add(&mut d, &mut id_source, front, ViewPlace::At([150.0, 150.0]), scaled("1:2"));
    (d, id_source, id)
}

/// A view on the drawing's first sheet, showing no more for its reference parts.
fn add(d: &mut Drawing, id_source: &mut IdSource, kind: ViewKind, place: ViewPlace, settings: ViewOverrides) -> u64 {
    let id = d.allocate_id(id_source).unwrap();
    let sheet = d.sheets[0].id;
    d.add_views([Arc::new(View {
        id,
        sheet,
        kind,
        place,
        settings,
        reference_shown_percent: 0.0,
        centre_marks: None,
        breaks: None,
        label: None,
        rotation: 0.0,
        name: String::new(),
    })]);
    id
}

/// View `id` of `d`, to change.
fn view_mut(d: &mut Drawing, id: u64) -> &mut View {
    d.views.iter_mut().find(|v| v.id == id).map(Arc::make_mut).unwrap()
}

fn projected(parent: u64, side: ProjectedSide) -> ViewKind {
    ViewKind::Projected { parent, side }
}

fn scaled(scale: &str) -> ViewOverrides {
    ViewOverrides { scale: Some(scale.parse().unwrap()), ..ViewOverrides::default() }
}

fn styled(style: VisualStyle) -> ViewOverrides {
    ViewOverrides { visual_style: Some(style), ..ViewOverrides::default() }
}

/// The front view, its right view lined up with it and drawing hidden lines too, and the right
/// view's top view placed apart.
fn three() -> (Drawing, IdSource, [u64; 3]) {
    let (mut d, mut id_source, front) = front();
    let hidden = styled(VisualStyle::VisibleHidden);
    let right = add(&mut d, &mut id_source, projected(front, ProjectedSide::Right), ViewPlace::Aligned(320.0), hidden);
    let top = add(&mut d, &mut id_source, projected(right, ProjectedSide::Above), ViewPlace::At([320.0, 250.0]), ViewOverrides::default());
    d.validate().unwrap();
    (d, id_source, [front, right, top])
}

fn file(d: &Drawing) -> Value {
    serde_json::from_str(&d.to_json().unwrap()).unwrap()
}

/// Why `d`'s file, changed by `edit`, is refused, or "read".
fn refused(d: &Drawing, edit: impl FnOnce(&mut Value)) -> String {
    let mut v = file(d);
    edit(&mut v);
    Drawing::from_json(&v.to_string()).map_or_else(|e| e.to_string(), |_| "read".into())
}

/// A view saves its kind, its place and what it sets itself, and nothing it leaves out; the views
/// save by id, and the drawing saves its projection. It reads back as saved, the same bytes again,
/// and an older drawing reads with no views, in third angle.
#[test]
fn views_save_what_they_set_and_read_back_as_saved() {
    let (d, _, [front, right, top]) = three();
    let v = file(&d);
    let [front_id, right_id, top_id, sheet, source] = [front, right, top, d.sheets[0].id, d.sources[0].id].map(ids::encode);
    assert_eq!(v["projection"], json!("third"));
    assert_eq!(
        v["views"],
        json!([
            {"id": front_id, "sheet": sheet, "kind": {"base": {"source": source, "view": "front"}}, "place": {"at": [150.0, 150.0]}, "settings": {"scale": "1:2"}},
            {"id": top_id, "sheet": sheet, "kind": {"projected": {"parent": right_id, "side": "above"}}, "place": {"at": [320.0, 250.0]}},
            {"id": right_id, "sheet": sheet, "kind": {"projected": {"parent": front_id, "side": "right"}}, "place": {"aligned": 320.0}, "settings": {"visual_style": "visible_hidden"}},
        ])
    );
    let reopened = Drawing::from_json(&d.to_json().unwrap()).unwrap();
    assert_eq!(reopened, d);
    assert_eq!(reopened.to_json().unwrap(), d.to_json().unwrap());
    let mut first = v.clone();
    first["projection"] = json!("first");
    assert_eq!(Drawing::from_json(&first.to_string()).unwrap().projection, Projection::First);
    let older = json!({
        "format": DRAWING.format_string(1), "id": "0000000000002", "name": "Old", "sources": [], "language": "en",
        "sheets": [{"id": "0000000000001", "name": "S", "sheet": {"size": {"standard": "a4"}}}]
    });
    let old = Drawing::from_json(&older.to_string()).unwrap();
    assert!(old.views.is_empty() && old.projection == Projection::Third);
    assert_eq!(file(&old).get("views"), None, "no views, none written");
}

/// A view takes the views projected from it, through others and whichever way their ids sort, and
/// nothing above it or beside it; none given, none taken.
#[test]
fn a_views_projected_views_are_found_down_its_chains() {
    let (mut d, mut id_source, [front, right, top]) = three();
    let left = add(&mut d, &mut id_source, projected(front, ProjectedSide::Left), ViewPlace::Aligned(20.0), ViewOverrides::default());
    let set = |ids: &[u64]| ids.iter().copied().collect::<BTreeSet<u64>>();
    assert_eq!(d.with_projected(&set(&[front])), set(&[front, right, top, left]));
    assert_eq!(d.with_projected(&set(&[right])), set(&[right, top]));
    assert_eq!(d.with_projected(&set(&[top, left])), set(&[top, left]));
    assert_eq!(d.with_projected(&set(&[])), set(&[]));
    assert_eq!(d.with_projected(&set(&[99])), set(&[99]));
}

/// What a view shows saves in its settings, follows down its chain until a view sets its own, and
/// reads back as the same bytes; a view that sets neither saves neither.
#[test]
fn what_a_view_shows_follows_its_parent_and_saves_as_it_is() {
    let (mut d, _, [front, right, top]) = three();
    let paths = |ids: &[&[u64]]| -> OccurrencePaths { ids.iter().map(|path| path.to_vec()).collect() };
    let resolved = |d: &Drawing, id: u64| d.resolve_view(id).unwrap();
    let none = resolved(&d, top);
    assert_eq!((none.occurrences.value, none.occurrences.set_by, none.hide.value, none.hide.set_by), (None, SetBy::Default, None, SetBy::Default));
    view_mut(&mut d, front).settings.occurrences = Some(paths(&[&[7], &[]]));
    view_mut(&mut d, front).settings.hide = Some(paths(&[&[7, 8]]));
    d.validate().unwrap();
    let followed = resolved(&d, top);
    assert_eq!((followed.occurrences.value, followed.occurrences.set_by), (Some(paths(&[&[7], &[]])), SetBy::Parent(front)));
    assert_eq!((followed.hide.value, followed.hide.set_by), (Some(paths(&[&[7, 8]])), SetBy::Parent(front)));
    // An empty list is a setting of its own: hiding nothing, whatever the parent hides.
    view_mut(&mut d, right).settings.hide = Some(paths(&[]));
    let own = resolved(&d, top);
    assert_eq!((own.hide.value, own.hide.set_by), (Some(paths(&[])), SetBy::Parent(right)));
    assert_eq!(own.occurrences.set_by, SetBy::Parent(front), "each setting on its own");
    let v = file(&d);
    let listed = v["views"].as_array().unwrap();
    let saved = |id: u64| listed.iter().find(|view| view["id"] == json!(ids::encode(id))).unwrap();
    assert_eq!(saved(front)["settings"], json!({"scale": "1:2", "occurrences": [[7], []], "hide": [[7, 8]]}));
    assert_eq!(saved(right)["settings"], json!({"visual_style": "visible_hidden", "hide": []}));
    assert_eq!(saved(top).get("settings"), None);
    let reopened = Drawing::from_json(&d.to_json().unwrap()).unwrap();
    assert_eq!(reopened, d);
    assert_eq!(reopened.to_json().unwrap(), d.to_json().unwrap());
}

/// The choice's limits are kept on reading, at each side of each limit. A path no occurrence makes
/// reads: the record doesn't check it against the design.
#[test]
fn what_a_view_shows_keeps_its_limits_on_reading() {
    let (d, _, _) = three();
    let at = d.views.iter().position(|view| matches!(view.kind, ViewKind::Base { .. })).unwrap();
    let with = |key: &str, paths: Value| {
        refused(&d, |v| {
            v["views"][at]["settings"][key] = paths;
        })
    };
    let lists = |paths: usize, ids: usize| json!(vec![vec![1u64; ids]; paths]);
    // One id past the cap: 64 paths of 64, then one of 1.
    let one_past = json!([vec![vec![1u64; 64]; 64], vec![vec![1u64]]].concat());
    let cases = [
        ("occurrences", json!([[999_999]]), "read"),
        ("occurrences", json!([[]]), "read"),
        ("occurrences", json!([]), "read"),
        ("hide", json!([]), "read"),
        ("hide", lists(1000, 1), "read"),
        ("hide", lists(1001, 1), "at most 1000 occurrence paths"),
        ("occurrences", lists(1000, 1), "read"),
        ("occurrences", lists(1001, 0), "at most 1000 occurrence paths"),
        ("hide", lists(64, 64), "read"),
        ("hide", lists(65, 64), "4096 ids in all"),
        ("hide", one_past, "4096 ids in all"),
        ("occurrences", lists(1, 64), "read"),
        ("occurrences", lists(1, 65), "1..64 ids"),
        ("hide", lists(1, 65), "1..64 ids"),
        ("hide", json!([[]]), "hide []"),
        ("hide", json!([[1], []]), "hide []"),
        ("hide", json!(null), "read"),
        ("hide", json!([[-1]]), "invalid value"),
        ("occurrences", json!([[1.5]]), "invalid"),
        ("occurrences", json!(["a"]), "invalid"),
        ("occurrences", json!(7), "invalid"),
    ];
    for (key, paths, says) in cases {
        let e = with(key, paths.clone());
        assert!(e.contains(says), "{key} {}: {e}", paths.to_string().chars().take(60).collect::<String>());
    }
    // The ids of both lists count together.
    let both = refused(&d, |v| {
        v["views"][at]["settings"]["occurrences"] = lists(40, 64);
        v["views"][at]["settings"]["hide"] = lists(25, 64);
    });
    assert!(both.contains("4096 ids in all"), "{both}");
}

/// Which exploded view a view draws saves in its settings by the exploded view's id, follows down its
/// chain until a view sets its own (`assembled` included), and reads back as the same bytes; a view
/// that sets none saves none and draws assembled.
#[test]
fn an_exploded_choice_follows_its_parent_and_saves_as_it_is() {
    let (mut d, _, [front, right, top]) = three();
    let resolved = |d: &Drawing, id: u64| d.resolve_view(id).unwrap().exploded;
    assert_eq!(resolved(&d, top), Setting { value: Exploded::Assembled, set_by: SetBy::Default });
    view_mut(&mut d, front).settings.exploded = Some(Exploded::View(77));
    d.validate().unwrap();
    assert_eq!(resolved(&d, top), Setting { value: Exploded::View(77), set_by: SetBy::Parent(front) });
    assert_eq!(resolved(&d, front), Setting { value: Exploded::View(77), set_by: SetBy::This });
    // Assembled is a setting of its own: the views below it draw assembled whatever the base draws.
    view_mut(&mut d, right).settings.exploded = Some(Exploded::Assembled);
    assert_eq!(resolved(&d, top), Setting { value: Exploded::Assembled, set_by: SetBy::Parent(right) });
    let v = file(&d);
    let listed = v["views"].as_array().unwrap();
    let saved = |id: u64| listed.iter().find(|view| view["id"] == json!(ids::encode(id))).unwrap();
    // The design's ids, as occurrence paths save them: numbers.
    assert_eq!(saved(front)["settings"], json!({"scale": "1:2", "exploded": {"view": 77}}));
    assert_eq!(saved(right)["settings"], json!({"visual_style": "visible_hidden", "exploded": "assembled"}));
    assert_eq!(saved(top).get("settings"), None);
    let reopened = Drawing::from_json(&d.to_json().unwrap()).unwrap();
    assert_eq!(reopened, d);
    assert_eq!(reopened.to_json().unwrap(), d.to_json().unwrap());
}

/// An exploded choice reads whatever exploded view it names (one the design no longer has draws a
/// placeholder, never refuses the file), and anything that isn't a choice is refused.
#[test]
fn an_exploded_choice_keeps_its_limits_on_reading() {
    let (d, _, _) = three();
    let at = d.views.iter().position(|view| matches!(view.kind, ViewKind::Base { .. })).unwrap();
    let with = |choice: Value| {
        refused(&d, |v| {
            v["views"][at]["settings"]["exploded"] = choice;
        })
    };
    // What each reads as: "read", or a part of why it is refused ("" for refused, whatever the words).
    let cases = [
        (json!({"view": 999_999}), "read"),
        (json!({"view": u64::MAX}), "read"),
        (json!({"view": 0}), "read"),
        (json!("assembled"), "read"),
        (json!(null), "read"),
        (json!("exploded"), "unknown variant"),
        (json!({"view": "7"}), "invalid type"),
        (json!({"view": -1}), "invalid value"),
        (json!({"view": 1.5}), "invalid type"),
        (json!({"view": 7, "amount": 1}), ""),
        (json!({"view": null}), ""),
        (json!([]), ""),
        (json!(1.5), ""),
    ];
    for (choice, says) in cases {
        let e = with(choice.clone());
        assert!(if says.is_empty() { e != "read" } else { e.contains(says) }, "{choice}: {e}");
    }
}

/// A view's position saves in its settings as its joints' values, by the joints' ids, follows down its
/// chain until a view sets its own (`designed` included), and reads back as the same bytes; a view
/// that sets none saves none and draws the design as it places its parts.
#[test]
fn a_pose_follows_its_parent_and_saves_as_it_is() {
    let (mut d, _, [front, right, top]) = three();
    let resolved = |d: &Drawing, id: u64| d.resolve_view(id).unwrap().pose;
    assert_eq!(resolved(&d, top), Setting { value: Pose::Designed, set_by: SetBy::Default });
    let joints = [JointPose { joint: 77, values: vec![std::f64::consts::FRAC_PI_2] }, JointPose { joint: 78, values: vec![0.5, -12.0] }];
    let opened = Pose::Joints(Arc::from(joints));
    view_mut(&mut d, front).settings.pose = Some(opened.clone());
    d.validate().unwrap();
    assert_eq!(resolved(&d, top), Setting { value: opened.clone(), set_by: SetBy::Parent(front) });
    assert_eq!(resolved(&d, front), Setting { value: opened, set_by: SetBy::This });
    // Designed is a setting of its own: the views below it draw the design's placement whatever the base draws.
    view_mut(&mut d, right).settings.pose = Some(Pose::Designed);
    assert_eq!(resolved(&d, top), Setting { value: Pose::Designed, set_by: SetBy::Parent(right) });
    let v = file(&d);
    let listed = v["views"].as_array().unwrap();
    let saved = |id: u64| listed.iter().find(|view| view["id"] == json!(ids::encode(id))).unwrap();
    // The design's ids, as an exploded choice saves them: numbers; the values in radians and mm.
    let pose = json!({"joints": [{"joint": 77, "values": [std::f64::consts::FRAC_PI_2]}, {"joint": 78, "values": [0.5, -12.0]}]});
    assert_eq!(saved(front)["settings"], json!({"scale": "1:2", "pose": pose}));
    assert_eq!(saved(right)["settings"], json!({"visual_style": "visible_hidden", "pose": "designed"}));
    assert_eq!(saved(top).get("settings"), None);
    let reopened = Drawing::from_json(&d.to_json().unwrap()).unwrap();
    assert_eq!(reopened, d);
    assert_eq!(reopened.to_json().unwrap(), d.to_json().unwrap());
}

/// A view's position at a motion study's step saves as the study's id and the step, follows down its
/// chain as joint values do until a view sets its own, and reads back as the same bytes.
#[test]
fn a_study_step_follows_its_parent_and_saves_as_it_is() {
    let (mut d, _, [front, right, top]) = three();
    let resolved = |d: &Drawing, id: u64| d.resolve_view(id).unwrap().pose;
    let at = Pose::Study(StudyStep { id: 31, step: 40 });
    view_mut(&mut d, front).settings.pose = Some(at.clone());
    d.validate().unwrap();
    assert_eq!(resolved(&d, top), Setting { value: at.clone(), set_by: SetBy::Parent(front) });
    view_mut(&mut d, right).settings.pose = Some(Pose::Designed);
    assert_eq!(resolved(&d, top), Setting { value: Pose::Designed, set_by: SetBy::Parent(right) });
    let v = file(&d);
    let saved = v["views"].as_array().unwrap().iter().find(|view| view["id"] == json!(ids::encode(front))).cloned().unwrap();
    assert_eq!(saved["settings"], json!({"scale": "1:2", "pose": {"study": {"id": 31, "step": 40}}}));
    let reopened = Drawing::from_json(&d.to_json().unwrap()).unwrap();
    assert_eq!(reopened, d);
    assert_eq!(reopened.to_json().unwrap(), d.to_json().unwrap());
}

/// A position's limits are kept on reading, at each side of each limit. A joint the design no longer
/// has reads (the view skips it, never refuses the file), and anything that isn't a position is refused.
#[test]
fn a_pose_keeps_its_limits_on_reading() {
    let (d, _, _) = three();
    let at = d.views.iter().position(|view| matches!(view.kind, ViewKind::Base { .. })).unwrap();
    let with = |pose: Value| {
        refused(&d, |v| {
            v["views"][at]["settings"]["pose"] = pose;
        })
    };
    // Joints 0.. of a position, each with `values` values.
    let joints = |count: u64, values: usize| {
        let listed: Vec<Value> = (0..count).map(|joint| json!({"joint": joint, "values": vec![0.25; values]})).collect();
        json!({"joints": listed})
    };
    let one = |values: Value| json!({"joints": [{"joint": 7, "values": values}]});
    // What each reads as: "read", or a part of why it is refused ("" for refused, whatever the words).
    let cases = [
        (joints(64, 6), "read"),
        (joints(65, 1), "at most 64 joints"),
        (joints(1, 7), "1..6 values"),
        (joints(1, 0), "1..6 values"),
        (json!({"joints": []}), "at least one joint"),
        (one(json!([1e9, -1e9])), "read"),
        // A float past 1e9 is the file's own number check, before the position's.
        (one(json!([1.000001e9])), "is out of range"),
        // A whole number passes the file's check, so the position refuses it.
        (one(json!([1_000_001_000_u64])), "at most 1000000000"),
        (one(json!([-1_000_001_000_i64])), "at most 1000000000"),
        (json!({"joints": [{"joint": 999_999, "values": [1]}]}), "read"),
        (json!({"joints": [{"joint": 7, "values": [1]}, {"joint": 7, "values": [2]}]}), "each joint once"),
        (json!("designed"), "read"),
        (json!(null), "read"),
        (json!({"joints": [{"joint": -1, "values": [1]}]}), "invalid value"),
        (json!({"joints": [{"joint": "7", "values": [1]}]}), "invalid type"),
        (one(json!(["1"])), "invalid type"),
        (json!({"joints": [{"joint": 7, "values": [1], "limit": 2}]}), "unknown field"),
        (json!({"joints": [{"joint": 7}]}), "missing field"),
        (json!("posed"), "unknown variant"),
        (json!([]), ""),
        (json!(1.5), ""),
        // A study step: a study the design no longer has reads (the view draws the design's placement).
        (json!({"study": {"id": 999_999, "step": 0}}), "read"),
        (json!({"study": {"id": 3, "step": u32::MAX}}), "read"),
        (json!({"study": {"id": 3, "step": u64::from(u32::MAX) + 1}}), "invalid value"),
        (json!({"study": {"id": 3, "step": -1}}), "invalid value"),
        (json!({"study": {"id": 3, "step": 2.5}}), "invalid type"),
        (json!({"study": {"id": -1, "step": 0}}), "invalid value"),
        (json!({"study": {"step": 0}}), "missing field"),
        (json!({"study": {"id": 3}}), "missing field"),
        (json!({"study": {"id": 3, "step": 0, "at": 1}}), "unknown field"),
        (json!({"study": 3}), "invalid type"),
    ];
    for (pose, says) in cases {
        let e = with(pose.clone());
        assert!(if says.is_empty() { e != "read" } else { e.contains(says) }, "{}: {e}", pose.to_string().chars().take(60).collect::<String>());
    }
}

/// A view's overlays, the other positions it draws over its own, save in its settings as a list of
/// positions and follow down its chain until a view sets its own: `[]` is a setting of its own, as
/// `designed` is for a position. A view that sets none saves none and draws no overlay.
#[test]
fn overlays_follow_their_parent_and_save_as_they_are() {
    let (mut d, _, [front, right, top]) = three();
    let resolved = |d: &Drawing, id: u64| d.resolve_view(id).unwrap().overlays;
    assert_eq!(resolved(&d, top), Setting { value: Arc::from([]), set_by: SetBy::Default });
    let opened = Pose::Joints(Arc::from([JointPose { joint: 77, values: vec![std::f64::consts::FRAC_PI_2] }]));
    let overlays: Arc<[Pose]> = Arc::from([opened, Pose::Study(StudyStep { id: 31, step: 40 })]);
    view_mut(&mut d, front).settings.overlays = Some(overlays.clone());
    d.validate().unwrap();
    assert_eq!(resolved(&d, top), Setting { value: overlays.clone(), set_by: SetBy::Parent(front) });
    assert_eq!(resolved(&d, front), Setting { value: overlays, set_by: SetBy::This });
    view_mut(&mut d, right).settings.overlays = Some(Arc::from([]));
    assert_eq!(resolved(&d, top), Setting { value: Arc::from([]), set_by: SetBy::Parent(right) });
    let v = file(&d);
    let listed = v["views"].as_array().unwrap();
    let saved = |id: u64| listed.iter().find(|view| view["id"] == json!(ids::encode(id))).unwrap();
    let overlays = json!([{"joints": [{"joint": 77, "values": [std::f64::consts::FRAC_PI_2]}]}, {"study": {"id": 31, "step": 40}}]);
    assert_eq!(saved(front)["settings"], json!({"scale": "1:2", "overlays": overlays}));
    assert_eq!(saved(right)["settings"], json!({"visual_style": "visible_hidden", "overlays": []}));
    assert_eq!(saved(top).get("settings"), None);
    let reopened = Drawing::from_json(&d.to_json().unwrap()).unwrap();
    assert_eq!(reopened, d);
    assert_eq!(reopened.to_json().unwrap(), d.to_json().unwrap());
}

/// A view's overlays keep their limits on reading: at most 8, each a position a view may hold
/// ([`check_pose`]); `designed` is one.
#[test]
fn overlays_keep_their_limits_on_reading() {
    let (d, _, _) = three();
    let at = d.views.iter().position(|view| matches!(view.kind, ViewKind::Base { .. })).unwrap();
    let with = |overlays: Value| {
        refused(&d, |v| {
            v["views"][at]["settings"]["overlays"] = overlays;
        })
    };
    let posed = json!({"joints": [{"joint": 7, "values": [1]}]});
    let cases = [
        (json!(vec![posed.clone(); 8]), "read"),
        (json!(vec![posed.clone(); 9]), "at most 8 overlays"),
        (json!([]), "read"),
        (json!(["designed", {"study": {"id": 3, "step": 2}}]), "read"),
        (json!([{"joints": []}]), "at least one joint"),
        (json!([{"joints": [{"joint": 7, "values": [1]}, {"joint": 7, "values": [2]}]}]), "each joint once"),
        (json!(null), "read"),
        (json!("designed"), ""),
        (json!([1.5]), ""),
    ];
    for (overlays, says) in cases {
        let e = with(overlays.clone());
        assert!(if says.is_empty() { e != "read" } else { e.contains(says) }, "{}: {e}", overlays.to_string().chars().take(60).collect::<String>());
    }
}

/// A view's configuration saves as the row's id, as an exploded view's choice saves its view, and
/// follows down its chain until a view sets its own. "active" is a setting of its own: a child can
/// draw the active configuration under a parent that draws another. A view that sets none saves
/// nothing and draws the active one.
#[test]
fn a_configuration_follows_its_parent_and_saves_by_its_row_id() {
    let (mut d, _, [front, right, top]) = three();
    let resolved = |d: &Drawing, id: u64| d.resolve_view(id).unwrap().configuration;
    assert_eq!(resolved(&d, top), Setting { value: ViewConfiguration::Active, set_by: SetBy::Default });
    view_mut(&mut d, front).settings.configuration = Some(ViewConfiguration::Row(17));
    d.validate().unwrap();
    assert_eq!(resolved(&d, right), Setting { value: ViewConfiguration::Row(17), set_by: SetBy::Parent(front) });
    assert_eq!(resolved(&d, top), Setting { value: ViewConfiguration::Row(17), set_by: SetBy::Parent(front) });
    view_mut(&mut d, right).settings.configuration = Some(ViewConfiguration::Active);
    assert_eq!(resolved(&d, top), Setting { value: ViewConfiguration::Active, set_by: SetBy::Parent(right) });
    assert_eq!(resolved(&d, front), Setting { value: ViewConfiguration::Row(17), set_by: SetBy::This });
    let v = file(&d);
    let saved = |id: u64| v["views"].as_array().unwrap().iter().find(|view| view["id"] == json!(ids::encode(id))).cloned().unwrap();
    assert_eq!(saved(front)["settings"], json!({"scale": "1:2", "configuration": {"row": 17}}));
    assert_eq!(saved(right)["settings"]["configuration"], json!("active"));
    assert_eq!(saved(top)["settings"].get("configuration"), None);
    let reopened = Drawing::from_json(&d.to_json().unwrap()).unwrap();
    assert_eq!(reopened, d);
    assert_eq!(reopened.to_json().unwrap(), d.to_json().unwrap());
}

/// A saved configuration reads as "active" or a row's id, whatever the id: a row the design no
/// longer has reads (the view says why where it draws, never refuses the file). Anything else is
/// refused, a row's name included: the file names rows by id.
#[test]
fn a_configuration_reads_as_active_or_a_row_id() {
    let (d, _, _) = three();
    let at = d.views.iter().position(|view| matches!(view.kind, ViewKind::Base { .. })).unwrap();
    let with = |configuration: Value| {
        refused(&d, |v| {
            v["views"][at]["settings"]["configuration"] = configuration;
        })
    };
    // What each reads as: "read", or a part of why it is refused ("" for refused, whatever the words).
    let cases = [
        (json!("active"), "read"),
        (json!(null), "read"),
        (json!({"row": 0}), "read"),
        (json!({"row": 999_999}), "read"),
        (json!({"row": u64::MAX}), "read"),
        (json!({"row": -1}), "invalid value"),
        (json!({"row": 1.5}), "invalid type"),
        (json!({"row": "Tall"}), "invalid type"),
        (json!("Tall"), "unknown variant"),
        (json!("Active"), "unknown variant"),
        (json!({"row": 3, "view": 4}), ""),
        (json!({"rows": [3]}), "unknown variant"),
        (json!(3), ""),
        (json!([]), ""),
    ];
    for (configuration, says) in cases {
        let e = with(configuration.clone());
        assert!(if says.is_empty() { e != "read" } else { e.contains(says) }, "{configuration}: {e}");
    }
}

/// Seeded changes to a view's saved choice: each reads or is refused, never panics, and what reads
/// saves as the same bytes and resolves.
#[test]
fn seeded_changes_to_what_a_view_shows_read_or_are_refused() {
    let (d, _, ids_of) = three();
    let pick = |seed: u64, salt: u64, n: u64| ((seed ^ salt).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 33) % n;
    let id = |seed: u64, salt: u64| -> Value {
        [json!(1), json!(0), json!(u64::MAX), json!(-1), json!(1.5), json!("1"), json!(null), json!([1]), json!(f64::MAX)]
            [pick(seed, salt, 9) as usize]
            .clone()
    };
    let path = |seed: u64, salt: u64| -> Value {
        match pick(seed, salt, 6) {
            0 => json!([]),
            1 => json!(vec![1u64; 64]),
            2 => json!(vec![1u64; 65]),
            3 => id(seed, salt + 1),
            _ => json!((0..pick(seed, salt + 2, 4)).map(|i| id(seed, salt + 3 + i)).collect::<Vec<_>>()),
        }
    };
    for seed in 1..=500u64 {
        let list = |salt: u64| -> Value {
            match pick(seed, salt, 5) {
                0 => json!(null),
                1 => json!({"occurrences": []}),
                _ => json!((0..pick(seed, salt + 1, 4)).map(|i| path(seed, salt + 10 + i * 10)).collect::<Vec<_>>()),
            }
        };
        let at = pick(seed, 1, 3) as usize;
        let mut v = file(&d);
        v["views"][at]["settings"]["occurrences"] = list(100);
        v["views"][at]["settings"]["hide"] = list(200);
        v["views"][at]["settings"]["configuration"] = json!({"row": id(seed, 300)});
        let Ok(read) = Drawing::from_json(&v.to_string()) else { continue };
        let again = read.to_json().unwrap();
        assert_eq!(Drawing::from_json(&again).unwrap().to_json().unwrap(), again, "seed {seed}");
        for view in ids_of {
            read.resolve_view(view).unwrap();
        }
    }
}

/// A drawing lists its views by id, whatever order they were added in: the same views added the
/// other way round make the same drawing and save as the same bytes. A file that lists them in
/// another order (saved before views went by id, or edited by hand) reads by id and saves as those
/// bytes. An edit that leaves them in another order breaks the record's rule.
#[test]
fn views_are_listed_by_id_whatever_order_they_were_added_in() {
    let (d, _, added) = three();
    let mut by_id = added.to_vec();
    by_id.sort_unstable();
    assert_ne!(by_id, added, "the seed's ids aren't in the order the views were added in");
    let listed = |d: &Drawing| d.views.iter().map(|v| v.id).collect::<Vec<_>>();
    let saved: Vec<u64> = file(&d)["views"].as_array().unwrap().iter().map(|v| ids::decode(v["id"].as_str().unwrap()).unwrap()).collect();
    assert_eq!((listed(&d), saved), (by_id.clone(), by_id.clone()));
    let mut reversed = d.clone();
    reversed.views.clear();
    reversed.add_views(d.views.iter().rev().cloned());
    assert_eq!(reversed, d);
    let bytes = d.to_json().unwrap();
    assert_eq!(reversed.to_json().unwrap(), bytes);
    let mut other_order = file(&d);
    other_order["views"].as_array_mut().unwrap().reverse();
    let reopened = Drawing::from_json(&other_order.to_string()).unwrap();
    assert_eq!(reopened, d);
    assert_eq!((listed(&reopened), reopened.to_json().unwrap()), (by_id, bytes));
    let mut unsorted = d.clone();
    unsorted.views.reverse();
    assert_eq!(unsorted.validate().unwrap_err().to_string(), "a drawing lists its views by id");
}

/// What reading refuses, each rule by name: where a view is and what it draws, its parents, its
/// place and margin, its settings, its id, and how many views there are.
#[test]
fn the_views_rules_are_kept_on_reading() {
    let (mut d, mut id_source, [front, right, top]) = three();
    let [front_id, right_id, top_id] = [front, right, top].map(ids::encode);
    let nothing = ids::encode(99);
    let rule = |id: &str, rule: &str| format!("damaged drawing: view {id}: {rule}");
    // The file lists the views by id: front ([0]), top ([1]), then right ([2]).
    // Where it is and what it draws.
    let on = format!("it is on sheet {nothing}, which the drawing doesn't have");
    assert_eq!(refused(&d, |v| v["views"][2]["sheet"] = json!(nothing)), rule(&right_id, &on));
    let draws = format!("it draws source {nothing}, which the drawing doesn't have");
    assert_eq!(refused(&d, |v| v["views"][0]["kind"]["base"]["source"] = json!(nothing)), rule(&front_id, &draws));
    let no_scale = refused(&d, |v| {
        v["views"][0].as_object_mut().unwrap().remove("settings");
    });
    assert_eq!(no_scale, rule(&front_id, "a base view has a scale"));
    let lined_up = refused(&d, |v| v["views"][0]["place"] = json!({"aligned": 10.0}));
    assert_eq!(lined_up, rule(&front_id, "a base view is placed at a point: it has no parent to line up with"));
    let looking = |direction: Value| refused(&d, |v| v["views"][0]["kind"]["base"]["view"] = json!({"direction": direction, "up": [0.0, 0.0, 1.0]}));
    assert_eq!(looking(json!([0.0, 1.0, 0.0])), "read");
    assert_eq!(looking(json!([0.0, 0.0, 0.0])), rule(&front_id, "drawing view: the view direction is zero or not finite"));
    assert_eq!(looking(json!([0.0, 0.0, -1.0])), rule(&front_id, "drawing view: `up` lies along the view direction: give another up"));
    // Its parents: one that isn't a view, itself, and loops of two and three views.
    let parent = |view: usize, parent: &str| {
        let parent = parent.to_string();
        move |v: &mut Value| v["views"][view]["kind"] = json!({"projected": {"parent": parent, "side": "left"}})
    };
    let missing = format!("its parent {nothing} isn't one of the drawing's views");
    assert_eq!(refused(&d, parent(1, &nothing)), rule(&top_id, &missing));
    // Further up the chain, the view whose parent is missing is named. The top view is read
    // before the right view, so its chain finds the right view's missing parent.
    let further = format!("its chain of parents reaches view {right_id}, whose parent {nothing} isn't one of the drawing's views");
    assert_eq!(refused(&d, parent(2, &nothing)), rule(&top_id, &further));
    assert_eq!(refused(&d, parent(1, &front_id)), "read");
    assert_eq!(refused(&d, parent(1, &top_id)), rule(&top_id, "its chain of parents loops"));
    assert_eq!(refused(&d, parent(0, &right_id)), rule(&front_id, "its chain of parents loops"), "two views");
    assert_eq!(refused(&d, parent(0, &top_id)), rule(&front_id, "its chain of parents loops"), "three views");
    // A view lined up with its parent is on its parent's sheet; one placed apart may be on any.
    let other = d.allocate_id(&mut id_source).unwrap();
    let a4 = drawing_sheet::Sheet::standard(PaperSize::A4, Orientation::Landscape);
    d.sheets.push(Arc::new(Sheet {
        id: other,
        name: "Other".into(),
        sheet: a4,
        border: None,
        title_block: None,
        title_block_overrides: std::collections::BTreeMap::new(),
        dpi: 300.0,
        documents: None,
        excluded: Excluded::default(),
        line_group: None,
        terminator: None,
        saved_zones: false,
        scale: None,
        line_weights: Default::default(),
    }));
    let other_id = ids::encode(other);
    assert_eq!(
        refused(&d, |v| v["views"][2]["sheet"] = json!(other_id)),
        rule(&right_id, "a view lined up with its parent is on its parent's sheet")
    );
    assert_eq!(refused(&d, |v| v["views"][1]["sheet"] = json!(other_id)), "read");
    // Its place and its reference_shown_percent.
    let off_paper = "its place is at most 5000 mm from the sheet's origin";
    assert_eq!(refused(&d, |v| v["views"][1]["place"] = json!({"at": [5000.0, -5000.0]})), "read");
    assert_eq!(refused(&d, |v| v["views"][1]["place"] = json!({"at": [5000.001, 0.0]})), rule(&top_id, off_paper));
    assert_eq!(refused(&d, |v| v["views"][2]["place"] = json!({"aligned": -5000.001})), rule(&right_id, off_paper));
    for (percent, read) in [(0.0, true), (100.0, true), (-0.001, false), (100.001, false)] {
        let why = refused(&d, |v| v["views"][1]["reference_shown_percent"] = json!(percent));
        let expected = if read { "read".to_string() } else { rule(&top_id, "its reference_shown_percent is 0 to 100") };
        assert_eq!(why, expected, "{percent}");
    }
    // Its settings and its fields, only those it knows; a resolution is the sheet's, not a view's.
    let unknown: [fn(&mut Value); 5] = [
        |v| v["views"][0]["label"] = json!("A"),
        |v| v["views"][0]["settings"]["dpi"] = json!(300.0),
        |v| v["views"][0]["kind"]["base"]["scale"] = json!("1:1"),
        |v| v["views"][1]["kind"]["projected"]["aligned"] = json!(true),
        |v| v["views"][0]["place"] = json!({"at": [1.0, 2.0], "aligned": 3.0}),
    ];
    for (i, edit) in unknown.into_iter().enumerate() {
        assert!(refused(&d, edit).starts_with("damaged drawing: "), "{i}");
    }
    assert!(refused(&d, |v| v["views"][0]["settings"]["scale"] = json!("1:0")).starts_with("damaged drawing: "));
    // Its id is the drawing's: never another object's.
    let sheet_id = ids::encode(d.sheets[0].id);
    assert_eq!(refused(&d, |v| v["views"][2]["id"] = json!(front_id)), format!("damaged drawing: two objects have the id {front_id}"));
    assert_eq!(refused(&d, |v| v["views"][2]["id"] = json!(sheet_id)), format!("damaged drawing: two objects have the id {sheet_id}"));
    // At most MAX_VIEWS views.
    let many = |n: usize| {
        let mut v = file(&d);
        let one = v["views"][0].clone();
        v["views"] = Value::Array(
            (1..=n as u64)
                .map(|i| {
                    let mut view = one.clone();
                    view["id"] = json!(ids::encode(i));
                    view
                })
                .collect(),
        );
        Drawing::from_json(&v.to_string()).map(|d| d.views.len()).map_err(|e| e.to_string())
    };
    assert_eq!(many(MAX_VIEWS), Ok(MAX_VIEWS));
    assert_eq!(many(MAX_VIEWS + 1), Err(format!("damaged drawing: a drawing has at most {MAX_VIEWS} views")));
}

/// A chain of views is at most MAX_VIEW_DEPTH views, the base view one of them.
#[test]
fn a_chain_of_views_is_at_most_its_depth() {
    let (mut d, mut id_source, front) = front();
    let mut last = front;
    for _ in 1..MAX_VIEW_DEPTH {
        last = add(&mut d, &mut id_source, projected(last, ProjectedSide::Right), ViewPlace::At([10.0, 10.0]), ViewOverrides::default());
    }
    assert_eq!(d.views.len(), MAX_VIEW_DEPTH);
    d.validate().unwrap();
    let deepest = add(&mut d, &mut id_source, projected(last, ProjectedSide::Right), ViewPlace::At([10.0, 10.0]), ViewOverrides::default());
    let why = d.validate().unwrap_err().to_string();
    assert_eq!(why, format!("view {}: a chain of views is at most {MAX_VIEW_DEPTH} views", ids::encode(deepest)));
}

/// A view resolves through its chain of parents: its basis turned down the chain in the drawing's
/// projection, each setting from the nearest view that sets it, then the default, saying who gave
/// it, and its own reference_shown_percent.
#[test]
fn a_view_resolves_through_its_chain() {
    let (mut d, _, [front, right, top]) = three();
    let view = view_mut(&mut d, top);
    view.settings.tangent_edges = Some(TangentEdges::Show);
    view.reference_shown_percent = 2.0;
    let resolved = d.resolve_view(top).unwrap();
    assert_eq!(resolved.source, d.sources[0].id);
    let right_basis = projected_basis(&NamedView::Front.basis(), ProjectedSide::Right, Projection::Third).unwrap();
    assert_eq!(resolved.basis, projected_basis(&right_basis, ProjectedSide::Above, Projection::Third).unwrap());
    assert_eq!(resolved.scale, Setting { value: "1:2".parse().unwrap(), set_by: SetBy::Parent(front) });
    assert_eq!(resolved.visual_style, Setting { value: VisualStyle::VisibleHidden, set_by: SetBy::Parent(right) });
    assert_eq!(resolved.tangent_edges, Setting { value: TangentEdges::Show, set_by: SetBy::This });
    assert_eq!(resolved.reference_style, Setting { value: VisualStyle::Visible, set_by: SetBy::Default });
    assert_eq!(resolved.reference_hides_model, Setting { value: false, set_by: SetBy::Default });
    assert_eq!(resolved.reference_shown_percent, 2.0);
    // The base view gives its own; its projected views follow the drawing's projection.
    let base = d.resolve_view(front).unwrap();
    assert_eq!((base.basis, base.scale.set_by, base.visual_style.set_by), (NamedView::Front.basis(), SetBy::This, SetBy::Default));
    assert_eq!(d.resolve_view(right).unwrap().basis, NamedView::Right.basis());
    d.projection = Projection::First;
    assert_eq!(d.resolve_view(right).unwrap().basis, NamedView::Left.basis());
    // A view's own setting wins over its parent's.
    view_mut(&mut d, top).settings.visual_style = Some(VisualStyle::Visible);
    assert_eq!(d.resolve_view(top).unwrap().visual_style, Setting { value: VisualStyle::Visible, set_by: SetBy::This });
    // Four quarter turns the same way bring the front view back.
    let (mut d, mut id_source, front) = self::front();
    let mut last = front;
    for _ in 0..4 {
        last = add(&mut d, &mut id_source, projected(last, ProjectedSide::Right), ViewPlace::At([10.0, 10.0]), ViewOverrides::default());
    }
    let turned = d.resolve_view(last).unwrap().basis;
    let close = |a: Vec3, b: Vec3| (a - b).len() < 1e-12;
    assert!(close(turned.x, Vec3::X) && close(turned.y, Vec3::Z), "{turned:?}");
    assert_eq!(d.resolve_view(99).unwrap_err().to_string(), format!("the drawing has no view {}", ids::encode(99)));
}

/// A view no view of its chain sets a line group for draws in its sheet's, else its drawing's,
/// and says which gave it.
#[test]
fn a_view_draws_in_its_sheets_line_group_else_the_drawings() {
    let (mut d, _, [front, right, _]) = three();
    assert_eq!(d.resolve_view(right).unwrap().line_group, Setting { value: LineGroup::Mm0_5, set_by: SetBy::Drawing });
    d.line_group = LineGroup::Mm1;
    assert_eq!(d.resolve_view(right).unwrap().line_group, Setting { value: LineGroup::Mm1, set_by: SetBy::Drawing });
    Arc::make_mut(&mut d.sheets[0]).line_group = Some(LineGroup::Mm0_35);
    for view in [front, right] {
        assert_eq!(d.resolve_view(view).unwrap().line_group, Setting { value: LineGroup::Mm0_35, set_by: SetBy::Sheet });
    }
}

/// A view's own line group beats its sheet's, and the views projected from it follow it.
#[test]
fn a_views_own_line_group_beats_its_sheets_and_its_children_follow() {
    let (mut d, _, [front, right, top]) = three();
    Arc::make_mut(&mut d.sheets[0]).line_group = Some(LineGroup::Mm0_35);
    view_mut(&mut d, right).settings.line_group = Some(LineGroup::Mm0_7);
    assert_eq!(d.resolve_view(right).unwrap().line_group, Setting { value: LineGroup::Mm0_7, set_by: SetBy::This });
    assert_eq!(d.resolve_view(top).unwrap().line_group, Setting { value: LineGroup::Mm0_7, set_by: SetBy::Parent(right) });
    assert_eq!(d.resolve_view(front).unwrap().line_group.set_by, SetBy::Sheet);
    // Saved with the view, and read back.
    let v = file(&d);
    let saved = v["views"].as_array().unwrap().iter().find(|v| v["id"] == json!(ids::encode(right))).unwrap();
    assert_eq!(saved["settings"]["line_group"], json!("0.7"));
    assert_eq!(Drawing::from_json(&v.to_string()).unwrap().resolve_view(top).unwrap().line_group.value, LineGroup::Mm0_7);
}

/// A base view with no scale of its own, and the views projected from it, draw at its sheet's; its
/// own beats the sheet's. With neither, the drawing is refused.
#[test]
fn a_base_view_with_no_scale_follows_its_sheets() {
    let (mut d, _, [front, right, top]) = three();
    assert!(file(&d)["sheets"][0].get("scale").is_none(), "a sheet with no scale saves none");
    Arc::make_mut(&mut d.sheets[0]).scale = Some("1:5".parse().unwrap());
    let scale = |d: &Drawing, view: u64| d.resolve_view(view).unwrap().scale;
    assert_eq!(scale(&d, front), Setting { value: "1:2".parse().unwrap(), set_by: SetBy::This });
    assert_eq!(scale(&d, top), Setting { value: "1:2".parse().unwrap(), set_by: SetBy::Parent(front) });
    assert_eq!(d.sheet_scale(d.sheets[0].id), Some("1:5".parse().unwrap()), "the sheet's own, whatever its views draw at");
    view_mut(&mut d, front).settings.scale = None;
    d.validate().unwrap();
    for view in [front, right, top] {
        assert_eq!(scale(&d, view), Setting { value: "1:5".parse().unwrap(), set_by: SetBy::Sheet });
    }
    // Saved with the sheet, not the view, and read back.
    let v = file(&d);
    assert_eq!(v["sheets"][0]["scale"], json!("1:5"));
    assert!(v["views"].as_array().unwrap().iter().all(|view| view["settings"].get("scale").is_none()), "{v}");
    assert_eq!(scale(&Drawing::from_json(&v.to_string()).unwrap(), top).value, "1:5".parse().unwrap());
    let why = refused(&d, |v| {
        v["sheets"][0].as_object_mut().unwrap().remove("scale");
    });
    assert!(why.contains("has a scale"), "{why}");
}

/// When a sheet stops having a scale, the base views that followed it keep it as their own; a view
/// with its own and the projected views, which follow their parents, are left as they are.
#[test]
fn views_keep_the_scale_their_sheet_had() {
    let (mut d, mut id_source, [front, right, top]) = three();
    let source = d.sources[0].id;
    let base = ViewKind::Base { source, view: ViewDirection::Named(NamedView::Top) };
    let own = add(&mut d, &mut id_source, base, ViewPlace::At([80.0, 80.0]), scaled("2:1"));
    view_mut(&mut d, front).settings.scale = None;
    d.keep_scale(d.sheets[0].id, "1:5".parse().unwrap());
    let set = |id: u64| d.view(id).unwrap().settings.scale.map(|scale| scale.to_string());
    assert_eq!([front, right, top, own].map(set), [Some("1:5".into()), None, None, Some("2:1".into())]);
    d.validate().unwrap();
}

/// A view placed at a point is there; one lined up with its parent takes its own place along the
/// free axis and its parent's centre across it, down a chain, and follows when the parent moves;
/// one placed apart stays. A base view lined up with nothing has no place, nor its views.
#[test]
fn a_views_centre_is_its_point_or_lined_up_with_its_parent() {
    let (mut d, mut id_source, [front, right, top]) = three();
    let back = add(&mut d, &mut id_source, projected(right, ProjectedSide::Right), ViewPlace::Aligned(450.0), ViewOverrides::default());
    let below = add(&mut d, &mut id_source, projected(right, ProjectedSide::Below), ViewPlace::Aligned(60.0), ViewOverrides::default());
    d.validate().unwrap();
    let centres = |d: &Drawing| [front, right, top, back, below].map(|id| d.view_centre(id).unwrap());
    let at = |x, y| Vec2::new(x, y);
    assert_eq!(centres(&d), [at(150.0, 150.0), at(320.0, 150.0), at(320.0, 250.0), at(450.0, 150.0), at(320.0, 60.0)]);
    view_mut(&mut d, front).place = ViewPlace::At([140.0, 130.0]);
    assert_eq!(centres(&d), [at(140.0, 130.0), at(320.0, 130.0), at(320.0, 250.0), at(450.0, 130.0), at(320.0, 60.0)]);
    view_mut(&mut d, front).place = ViewPlace::Aligned(10.0);
    for id in [front, right, top, back, below] {
        assert_eq!(d.view_centre(id).unwrap_err().to_string(), format!("base view {} isn't placed at a point", ids::encode(front)));
    }
    assert_eq!(d.view_centre(99).unwrap_err().to_string(), format!("the drawing has no view {}", ids::encode(99)));
}

#[test]
fn automatic_centre_mark_rule_round_trips_and_keeps_missing_references() {
    let (mut d, _, id) = front();
    assert!(file(&d)["views"][0].get("centre_marks").is_none());
    let edge = ModelEdge { body: "Plate".into(), origin_feature: 1, name: "top|hole".into(), path: vec![7, 9] };
    view_mut(&mut d, id).centre_marks = Some(AutoMarks { exclude: vec![edge.clone()], kinds: None });
    let saved = d.to_json().unwrap();
    let reopened = Drawing::from_json(&saved).unwrap();
    assert_eq!(reopened.view(id).unwrap().centre_marks.as_ref().unwrap().exclude, vec![edge]);
    assert_eq!(reopened.to_json().unwrap(), saved);
    let mut old = file(&d);
    old["views"][0].as_object_mut().unwrap().remove("centre_marks");
    let old = Drawing::from_json(&old.to_string()).unwrap();
    assert!(old.view(id).unwrap().centre_marks.is_none());
    // No model lookup is required to read a lost exclusion.
    assert!(reopened.validate().is_ok());
}

#[test]
fn automatic_centre_mark_rule_refuses_invalid_or_duplicate_exclusions() {
    let (mut d, _, id) = front();
    let edge = ModelEdge { body: "Plate".into(), origin_feature: 1, name: "top|hole".into(), path: vec![7] };
    view_mut(&mut d, id).centre_marks = Some(AutoMarks { exclude: vec![edge.clone()], kinds: None });
    assert!(d.validate().is_ok());
    let mut other = edge.clone();
    other.path = vec![8];
    view_mut(&mut d, id).centre_marks.as_mut().unwrap().exclude.push(other);
    assert!(d.validate().is_ok(), "different occurrences are distinct");
    view_mut(&mut d, id).centre_marks.as_mut().unwrap().exclude.push(edge);
    assert!(d.validate().unwrap_err().to_string().contains("listed twice"));
    view_mut(&mut d, id).centre_marks.as_mut().unwrap().exclude =
        vec![ModelEdge { body: String::new(), origin_feature: 0, name: "edge".into(), path: vec![] }];
    assert!(d.validate().is_err());
    view_mut(&mut d, id).centre_marks.as_mut().unwrap().exclude =
        vec![ModelEdge { body: "Plate".into(), origin_feature: 1, name: "edge".into(), path: vec![1] }; MAX_MARK_EXCLUSIONS + 1];
    assert!(d.validate().unwrap_err().to_string().contains("at most"));
}

#[test]
fn complete_rim_uses_angular_union_not_sum() {
    use crate::drawing::auto_marks::full_rim;
    use std::f64::consts::{FRAC_PI_2, PI, TAU};

    let tol = 1e-8;
    assert!(full_rim(&[(0.0, PI), (PI, PI)], tol));
    assert!(full_rim(&[(PI, -PI), (0.0, -PI)], tol));
    assert!(full_rim(&[(FRAC_PI_2, PI), (3.0 * FRAC_PI_2, PI)], tol));
    assert!(full_rim(&[(0.3, TAU)], tol));
    assert!(!full_rim(&[(0.0, PI), (0.0, PI)], tol), "overlapping halves do not cover a circle");
    assert!(!full_rim(&[(0.0, FRAC_PI_2)], tol));
    assert!(full_rim(&[(0.0, PI), (PI + tol / 2.0, PI - tol)], tol));
    assert!(!full_rim(&[(0.0, PI), (PI + 2.0 * tol, PI - 2.0 * tol)], tol));
    assert!(!full_rim(&[(tol * 0.75, TAU - tol * 1.5)], tol), "both ends form one gap across the seam");
    assert!(!full_rim(&[(0.0, PI), (f64::NAN, PI)], tol));
    assert!(!full_rim(&[(0.0, f64::INFINITY)], tol));
    assert!(!full_rim(&[(0.0, 2.0 * TAU)], tol));
    assert!(!full_rim(&[], tol));
    assert!(!full_rim(&[(0.0, TAU)], f64::NAN));
    assert!(!full_rim(&vec![(0.0, TAU); crate::drawing::auto_marks::MAX_RIM_ARCS + 1], tol));
}

#[test]
fn auto_mark_grouping_requires_complete_rims_and_topological_association() {
    use crate::drawing::auto_marks::{CircularEdge, group_candidates};
    use crate::drawing::dimension::ModelEdge;
    use cad_values::Vec2;
    use std::f64::consts::{PI, TAU};

    let edge = |name: &str, radius, depth, faces: &[u32], path: &[u64], spans: Vec<(f64, f64)>| CircularEdge {
        edge: ModelEdge { body: "Part".into(), origin_feature: 1, name: name.into(), path: path.to_vec() },
        index: name.as_bytes().first().copied().unwrap_or_default() as usize,
        faces: faces.to_vec(),
        center: Vec2::new(10.0, 20.0),
        radius,
        depth,
        spans,
        exact: true,
        bore: None,
    };
    let candidates = vec![
        edge("a", 6.0, 0.0, &[1, 2], &[], vec![(0.0, PI)]),
        edge("b", 6.0, 0.0, &[1, 3], &[], vec![(PI, PI)]),
        edge("c", 6.0, 40.0, &[2, 9], &[], vec![(0.0, TAU)]),
        edge("d", 10.0, 0.0, &[9, 4], &[], vec![(0.0, TAU)]),
        edge("e", 6.0, 0.0, &[90], &[], vec![(0.0, TAU)]),
        edge("f", 6.0, 0.0, &[1, 2], &[5], vec![(0.0, TAU)]),
        edge("g", 3.0, 0.0, &[80], &[], vec![(0.0, PI / 2.0)]),
        edge("h", 4.0, 0.0, &[70], &[], vec![(0.0, PI)]),
        edge("i", 4.0, 0.0, &[70], &[], vec![(0.0, PI)]),
    ];
    let grouped = group_candidates(&candidates).unwrap();
    assert_eq!(grouped.len(), 3);
    let bore = grouped.iter().find(|mark| mark.radius == 10.0).unwrap();
    assert_eq!(bore.sources.iter().map(|edge| edge.name.as_str()).collect::<Vec<_>>(), ["a", "b", "c", "d"]);
    assert!(grouped.iter().any(|mark| mark.sources.len() == 1 && mark.sources[0].name == "e"));
    assert!(grouped.iter().any(|mark| mark.sources.len() == 1 && mark.sources[0].path == [5]));
    let mut reversed = candidates.clone();
    reversed.reverse();
    assert_eq!(group_candidates(&reversed).unwrap(), grouped);
    let mut invalid = candidates.clone();
    invalid[0].spans[0].0 = f64::NAN;
    assert!(group_candidates(&invalid).is_err());
}

/// A keyway hole whose wall the kernel split in two: the piece with the keyway's gap is in the
/// bore and its rim arc says so, but the bore pass left the other piece out (its rim arc has no
/// bore). The two arcs still meet one bore and no other, so the hole gets its mark; arcs that
/// name two bores, or none, still need a whole rim.
#[test]
fn a_split_keyway_bore_with_one_piece_left_out_still_gets_a_mark() {
    use crate::drawing::auto_marks::{CircularEdge, group_candidates};
    use crate::drawing::dimension::ModelEdge;
    use cad_values::Vec2;
    use std::f64::consts::PI;

    let edge = |name: &str, spans: Vec<(f64, f64)>, bore: Option<usize>| CircularEdge {
        edge: ModelEdge { body: "Part".into(), origin_feature: 1, name: name.into(), path: Vec::new() },
        index: name.as_bytes().first().copied().unwrap_or_default() as usize,
        faces: vec![1],
        center: Vec2::new(10.0, 20.0),
        radius: 6.0,
        depth: 0.0,
        spans,
        exact: true,
        bore,
    };
    let keyway = |a: Option<usize>, b: Option<usize>| vec![edge("a", vec![(0.3, PI - 0.3)], a), edge("b", vec![(PI, PI)], b)];
    assert_eq!(group_candidates(&keyway(Some(0), None)).unwrap().len(), 1);
    assert_eq!(group_candidates(&keyway(None, Some(0))).unwrap().len(), 1);
    assert_eq!(group_candidates(&keyway(Some(0), Some(0))).unwrap().len(), 1);
    assert!(group_candidates(&keyway(Some(0), Some(1))).unwrap().is_empty(), "two bores");
    assert!(group_candidates(&keyway(None, None)).unwrap().is_empty(), "no bore");
}

/// View `id`'s letter, if it has one.
fn letter(d: &Drawing, id: u64) -> Option<String> {
    d.view(id)?.label.as_ref().map(|label| label.letter.clone())
}

/// A view placed apart from its projection place gets the first letter no view holds, I, O and Q
/// skipped; one lined up with its parent or a base view gets none. A freed letter comes back while
/// letters are reused, never once they aren't, and the letters given are counted either way.
#[test]
fn a_view_placed_apart_gets_the_first_free_letter() {
    let (mut d, mut id_source, [front, right, top]) = three();
    for id in [front, right, top] {
        d.give_letter(id).unwrap();
    }
    assert_eq!([front, right, top].map(|id| letter(&d, id)), [None, None, Some("A".into())]);
    let label = d.view(top).unwrap().label.clone().unwrap();
    let built_in = (PaperText::built_in(VIEW_WORDS), PaperText::built_in(SCALE_WORDS));
    assert_eq!(((label.words, label.scale_words), label.shown, label.offset), (built_in, true, None));
    let mut apart = |d: &mut Drawing| {
        let id = add(d, &mut id_source, projected(front, ProjectedSide::Below), ViewPlace::At([150.0, 40.0]), ViewOverrides::default());
        d.give_letter(id).unwrap();
        id
    };
    let more: Vec<u64> = (0..8).map(|_| apart(&mut d)).collect();
    let given: Vec<String> = more.iter().filter_map(|id| letter(&d, *id)).collect();
    assert_eq!(given, ["B", "C", "D", "E", "F", "G", "H", "J"], "I is skipped");
    assert_eq!(d.view_letters, ViewLetters { reuse: true, given: 9 });
    // A letter already there stays; a view freed of its letter's holder gives it back.
    d.give_letter(top).unwrap();
    assert_eq!(letter(&d, top).as_deref(), Some("A"));
    d.views.retain(|v| v.id != top);
    let again = apart(&mut d);
    assert_eq!(letter(&d, again).as_deref(), Some("A"), "a freed letter comes back");
    d.views.retain(|v| v.id != more[0]);
    d.view_letters.reuse = false;
    let past = apart(&mut d);
    assert_eq!(letter(&d, past).as_deref(), Some("K"), "never again once letters aren't reused: B stays free");
    assert_eq!(d.view_letters.given, 10);
    d.validate().unwrap();
    let reopened = Drawing::from_json(&d.to_json().unwrap()).unwrap();
    assert_eq!(reopened.view_letters, d.view_letters, "saved");
}

/// A view's label reads `VIEW` and its letter, its name, then its scale when it isn't its sheet's,
/// each part as typed and only when shown; a view in its projection place, or one whose label is
/// hidden, draws none and keeps its letter.
#[test]
fn a_views_label_reads_its_shown_parts() {
    let (mut d, _, [front, right, top]) = three();
    d.give_letter(top).unwrap();
    assert_eq!(d.label_text(top, &english).as_deref(), Some("VIEW A"));
    assert_eq!((d.label_text(front, &english), d.label_text(right, &english)), (None, None), "no label");
    view_mut(&mut d, top).settings.scale = Some("2:1".parse().unwrap());
    assert_eq!(d.label_text(top, &english).as_deref(), Some("VIEW A\nSCALE 2:1"), "the sheet's scale is its base view's, 1:2");
    let label = view_mut(&mut d, top).label.as_mut().unwrap();
    label.words = PaperText::typed("");
    label.name = "BRACKET END".into();
    label.scale_words = PaperText::typed("ECHELLE");
    assert_eq!(d.label_text(top, &english).as_deref(), Some("A\nBRACKET END\nECHELLE 2:1"));
    let label = view_mut(&mut d, top).label.as_mut().unwrap();
    (label.show_letter, label.show_scale) = (false, false);
    assert_eq!(d.label_text(top, &english).as_deref(), Some("BRACKET END"));
    view_mut(&mut d, top).label.as_mut().unwrap().name.clear();
    assert_eq!(d.label_text(top, &english), None, "nothing shown");
    view_mut(&mut d, top).label.as_mut().unwrap().show_letter = true;
    view_mut(&mut d, top).label.as_mut().unwrap().shown = false;
    assert_eq!((d.label_text(top, &english), letter(&d, top).as_deref()), (None, Some("A")), "hidden, its letter kept");
    view_mut(&mut d, top).label.as_mut().unwrap().shown = true;
    view_mut(&mut d, top).place = ViewPlace::Aligned(320.0);
    assert_eq!((d.label_text(top, &english), letter(&d, top).as_deref()), (None, Some("A")), "back in its projection place");
}

/// A view's own name (#24734) prints as its label's name line while the label has none of its
/// own; the label's wins when it has one, and a view without a label prints it nowhere.
#[test]
fn a_views_label_prints_its_name_unless_it_has_its_own() {
    let (mut d, _, [front, _, top]) = three();
    d.give_letter(top).unwrap();
    view_mut(&mut d, top).name = "Lug end".into();
    assert_eq!(d.label_text(top, &english).as_deref(), Some("VIEW A\nLug end"));
    view_mut(&mut d, top).label.as_mut().unwrap().name = "BRACKET END".into();
    assert_eq!(d.label_text(top, &english).as_deref(), Some("VIEW A\nBRACKET END"), "the label's own name line wins");
    view_mut(&mut d, front).name = "Side".into();
    assert_eq!(d.label_text(front, &english), None, "no label, nothing printed");
}

/// A label's letter is one to three capitals, its words one line each, and its offset a point on
/// paper; a letter two views hold opens (a hand edit), and giving one of them a letter gives it
/// another.
#[test]
fn a_label_keeps_the_records_rules_and_a_doubled_letter_opens() {
    let (mut d, mut id_source, [front, _, top]) = three();
    d.give_letter(top).unwrap();
    let at = |v: &mut Value| v["views"].as_array_mut().unwrap().iter_mut().find(|v| v["label"].is_object()).unwrap()["label"].take();
    let with = |d: &Drawing, key: &str, value: Value| {
        refused(d, |v| {
            let mut label = at(v);
            label[key] = value;
            let views = v["views"].as_array_mut().unwrap();
            views.iter_mut().find(|v| v["label"].is_null() && v["place"]["at"].is_array() && v["kind"]["projected"].is_object()).unwrap()["label"] =
                label;
        })
    };
    assert_eq!(with(&d, "letter", json!("B")), "read");
    for (key, value) in [("letter", json!("a")), ("letter", json!("ABCD")), ("letter", json!("")), ("letter", json!("A1"))] {
        assert!(with(&d, key, value.clone()).contains("its letter is one to three capital letters A to Z"), "{key}: {value}");
    }
    assert!(with(&d, "name", json!("two\nlines")).contains("a label is one line"));
    assert!(with(&d, "words", json!("x".repeat(5000))).contains("a label is one line"));
    for offset in [json!([1e9, 0.0]), json!([0.0, -6000.0])] {
        assert!(with(&d, "offset", offset.clone()).contains("its label's offset is at most 5000 mm"), "{offset}");
    }
    let twin = add(&mut d, &mut id_source, projected(front, ProjectedSide::Below), ViewPlace::At([150.0, 40.0]), ViewOverrides::default());
    view_mut(&mut d, twin).label = d.view(top).unwrap().label.clone();
    let reopened = Drawing::from_json(&d.to_json().unwrap()).unwrap();
    assert_eq!(letter(&reopened, twin).as_deref(), Some("A"), "a doubled letter opens");
    d.give_letter(twin).unwrap();
    assert_eq!((letter(&d, top).as_deref(), letter(&d, twin).as_deref()), (Some("A"), Some("B")), "the copy takes the next");
}

/// [`three`], with a view lined up to the right of the right view (centre (450, 150)) and one lined up
/// below the front view (centre (150, 60)): the drawing, its id source, and the front, right, top,
/// back and below views' ids.
fn lined() -> (Drawing, IdSource, [u64; 5]) {
    let (mut d, mut id_source, [front, right, top]) = three();
    let back = add(&mut d, &mut id_source, projected(right, ProjectedSide::Right), ViewPlace::Aligned(450.0), ViewOverrides::default());
    let below = add(&mut d, &mut id_source, projected(front, ProjectedSide::Below), ViewPlace::Aligned(60.0), ViewOverrides::default());
    d.validate().unwrap();
    (d, id_source, [front, right, top, back, below])
}

/// `first`, then `rest` in id order: how a move lists the views it moved.
fn then_by_id<T>(first: (u64, T), mut rest: Vec<(u64, T)>) -> Vec<(u64, T)> {
    rest.sort_unstable_by_key(|(id, _)| *id);
    std::iter::once(first).chain(rest).collect()
}

/// `first`, then `rest` in id order, as ids alone.
fn ids_then_by_id(first: u64, rest: &[u64]) -> Vec<u64> {
    then_by_id((first, ()), rest.iter().map(|id| (*id, ())).collect()).into_iter().map(|(id, _)| id).collect()
}

/// The views lined up with a view are found down its line, through others and in id order; a view
/// placed apart ends the line, and so does what is lined up with it. All are still projected from it.
#[test]
fn the_views_lined_up_with_a_view_are_found_down_its_line() {
    let (mut d, mut id_source, [front, right, top, back, below]) = lined();
    let beside_top = add(&mut d, &mut id_source, projected(top, ProjectedSide::Right), ViewPlace::Aligned(450.0), ViewOverrides::default());
    d.validate().unwrap();
    let mut in_order = vec![right, back, below];
    in_order.sort_unstable();
    assert_eq!(d.lined_up_with(front), in_order);
    assert_eq!(d.lined_up_with(right), [back]);
    assert_eq!(d.lined_up_with(top), [beside_top]);
    assert_eq!(d.lined_up_with(back), Vec::<u64>::new());
    assert_eq!(d.lined_up_with(99), Vec::<u64>::new());
    let all = d.with_projected(&BTreeSet::from([front]));
    assert_eq!(all, BTreeSet::from([front, right, top, back, below, beside_top]), "placed apart or not");
}

/// A view moved on its sheet goes where it is dragged, and the views lined up with it follow by the
/// record's rule with their records as they were: the answer is it, then those whose centres changed.
/// A view placed apart stays.
#[test]
fn a_moved_view_takes_its_line_up_and_says_which_views_moved() {
    let (mut d, _, [front, right, top, back, below]) = lined();
    let records = |d: &Drawing| [right, top, back, below].map(|id| d.view(id).unwrap().place);
    let before = records(&d);
    let moved = d.move_view(front, Vec2::new(170.0, 155.0), false).unwrap();
    assert_eq!(moved, ids_then_by_id(front, &[right, back, below]));
    assert_eq!(d.view(front).unwrap().place, ViewPlace::At([170.0, 155.0]));
    let centres = |d: &Drawing| [front, right, top, back, below].map(|id| d.view_centre(id).unwrap());
    let at = |x, y| Vec2::new(x, y);
    assert_eq!(centres(&d), [at(170.0, 155.0), at(320.0, 155.0), at(320.0, 250.0), at(450.0, 155.0), at(170.0, 60.0)]);
    assert_eq!(records(&d), before, "they follow by the rule, not by a write");
    // Across only: the views to its right keep their centres, so only the one below it moved.
    assert_eq!(d.move_view(front, Vec2::new(180.0, 155.0), false).unwrap(), [front, below]);
    assert_eq!(d.view_centre(below).unwrap(), at(180.0, 60.0));
}

/// A view lined up with its parent takes only its free axis, and with `break_alignment` is placed apart
/// where it was dragged, its own line-up following; a view placed at a point takes both axes either
/// way. A move to where it is changes nothing, and an unknown view is refused and changes nothing.
#[test]
fn a_lined_up_view_keeps_to_its_line_unless_broken() {
    let (mut d, _, [front, right, top, back, below]) = lined();
    let at = |x, y| Vec2::new(x, y);
    assert_eq!(d.move_view(right, at(340.0, 999.0), false).unwrap(), [right], "the view beside it keeps its centre");
    assert_eq!((d.view(right).unwrap().place, d.view_centre(right).unwrap()), (ViewPlace::Aligned(340.0), at(340.0, 150.0)));
    assert_eq!(letter(&d, right), None, "moved along its line, it needs no letter");
    assert_eq!(d.move_view(below, at(999.0, 40.0), false).unwrap(), [below]);
    assert_eq!((d.view(below).unwrap().place, d.view_centre(below).unwrap()), (ViewPlace::Aligned(40.0), at(150.0, 40.0)));
    assert_eq!(d.move_view(right, at(340.0, 90.0), true).unwrap(), [right, back]);
    assert_eq!(d.view(right).unwrap().place, ViewPlace::At([340.0, 90.0]));
    assert!(letter(&d, right).is_some(), "placed apart, it is given its letter by the move itself");
    assert_eq!((d.view_centre(back).unwrap(), d.view_centre(front).unwrap()), (at(450.0, 90.0), at(150.0, 150.0)), "its parent stays");
    assert_eq!(d.move_view(top, at(330.0, 260.0), true).unwrap(), [top]);
    assert_eq!(d.view(top).unwrap().place, ViewPlace::At([330.0, 260.0]));
    let before = d.clone();
    assert_eq!(d.move_view(front, at(150.0, 150.0), false).unwrap(), [front]);
    assert_eq!(d, before, "where it is: nothing changes");
    assert_eq!(d.move_view(99, at(1.0, 1.0), false).unwrap_err().to_string(), format!("unknown view {}", ids::encode(99)));
    assert_eq!(d, before);
}

/// A view placed apart at a point takes the views lined up with it, each moved along its free axis as
/// it moved, so they keep their places beside it; a view placed apart from it isn't one of them.
#[test]
fn a_view_placed_apart_takes_its_line_up_beside_it() {
    let (d, _, [front, right, _, back, below]) = lined();
    let aligned = |id, along| (id, ViewPlace::Aligned(along));
    let moved = vec![aligned(right, 270.0), aligned(back, 400.0), aligned(below, 30.0)];
    assert_eq!(d.places_beside(front, Vec2::new(100.0, 120.0)).unwrap(), then_by_id((front, ViewPlace::At([100.0, 120.0])), moved));
    assert_eq!(d.places_beside(right, Vec2::new(200.0, 100.0)).unwrap(), [(right, ViewPlace::At([200.0, 100.0])), aligned(back, 330.0)]);
    assert!(d.places_beside(99, Vec2::new(1.0, 1.0)).is_err());
}

/// A full cutting line, horizontal at height 5, its arrows to its right.
fn cutting() -> CuttingLine {
    CuttingLine::new(SectionKind::Full, vec![Vec2::new(-30.0, 5.0), Vec2::new(30.0, 5.0)], ArrowSide::Right).unwrap()
}

/// A section view of `parent`, cut along [`cutting`].
fn section(parent: u64) -> ViewKind {
    ViewKind::Section { parent, line: cutting() }
}

/// A section view of a projected view resolves through its chain: its basis is its line's turn of its
/// parent's, its cut is that line in its parent's plane, its settings follow its parents; a view
/// projected from it isn't cut. It saves its line in its kind and reads back the same bytes; it is
/// taken with its parent, needs and gets its letter.
#[test]
fn a_section_view_resolves_saves_and_goes_with_its_parent() {
    let (mut d, mut id_source, [front, right, top]) = three();
    let cut = add(&mut d, &mut id_source, section(right), ViewPlace::At([320.0, 60.0]), ViewOverrides::default());
    let beyond = add(&mut d, &mut id_source, projected(cut, ProjectedSide::Right), ViewPlace::At([400.0, 60.0]), ViewOverrides::default());
    d.validate().unwrap();
    let line = cutting();
    let right_basis = d.resolve_view(right).unwrap().basis;
    let resolved = d.resolve_view(cut).unwrap();
    assert_eq!(resolved.basis, line.basis(&right_basis).unwrap());
    assert_eq!(resolved.cut, Some(Cut { line: line.clone(), parent: right_basis, hatch_thin_faces: false, faces_only: None }));
    assert_eq!(resolved.scale, Setting { value: "1:2".parse().unwrap(), set_by: SetBy::Parent(front) });
    assert_eq!(resolved.visual_style, Setting { value: VisualStyle::VisibleHidden, set_by: SetBy::Parent(right) });
    let after = d.resolve_view(beyond).unwrap();
    assert_eq!((after.cut, after.basis), (None, projected_basis(&resolved.basis, ProjectedSide::Right, Projection::Third).unwrap()));
    assert_eq!(d.resolve_view(top).unwrap().cut, None);
    // Saved in its kind, the same bytes again.
    let v = file(&d);
    let saved = v["views"].as_array().unwrap().iter().find(|view| view["id"] == json!(ids::encode(cut))).unwrap();
    assert_eq!(saved["kind"]["section"]["parent"], json!(ids::encode(right)));
    assert_eq!(saved["kind"]["section"]["line"], serde_json::to_value(&line).unwrap());
    let reopened = Drawing::from_json(&d.to_json().unwrap()).unwrap();
    assert_eq!(reopened, d);
    assert_eq!(reopened.to_json().unwrap(), d.to_json().unwrap());
    // Taken with its parent and its parent's parents; it takes what is projected from it.
    let set = |ids: &[u64]| ids.iter().copied().collect::<BTreeSet<u64>>();
    assert_eq!(d.with_projected(&set(&[front])), set(&[front, right, top, cut, beyond]));
    assert_eq!(d.with_projected(&set(&[cut])), set(&[cut, beyond]));
    assert_eq!(d.view(cut).unwrap().kind.parent(), Some(right));
    assert_eq!(d.view(front).unwrap().kind.parent(), None);
    // It needs its letter wherever it is, and gets the next one.
    d.give_letter(top).unwrap();
    d.give_letter(cut).unwrap();
    assert!(d.view(cut).unwrap().needs_letter());
    assert_eq!((letter(&d, top).as_deref(), letter(&d, cut).as_deref()), (Some("A"), Some("B")));
    d.validate().unwrap();
}

#[test]
fn thin_section_hatches_round_trip_by_view_id_and_leave_with_the_section() {
    let (mut d, mut ids, front) = front();
    let section = add(&mut d, &mut ids, section(front), ViewPlace::At([320.0, 60.0]), ViewOverrides::default());
    let old = file(&d);
    assert!(old.get("thin_section_hatches").is_none());
    assert_eq!(Drawing::from_value(old).unwrap().hatch_thin_faces(section), Some(false));
    d.thin_section_hatches.insert(HatchedSection(section));
    let text = d.to_json().unwrap();
    assert_eq!(file(&d)["thin_section_hatches"], json!([ids::encode(section)]));
    for read in [Drawing::from_json(&text).unwrap(), Drawing::from_value(file(&d)).unwrap()] {
        assert!(read.resolve_view(section).unwrap().cut.unwrap().hatch_thin_faces);
        assert_eq!(read.to_json().unwrap(), text);
    }
    let bad = refused(&d, |v| v["thin_section_hatches"] = json!([ids::encode(front)]));
    assert!(bad.contains("only a section view"), "{bad}");
    d.remove_objects(&d.with_contents(vec![section]));
    d.validate().unwrap();
    assert!(file(&d).get("thin_section_hatches").is_none());
}

/// Sections that show their cut faces alone (#37702) save by view id, outside the views, so a file with
/// none keeps its bytes and an older reader draws the whole section. They resolve with their place, as a
/// detail of one does, and leave with the section. Only a section with a straight line can be one.
#[test]
fn cut_only_sections_round_trip_by_view_id_and_leave_with_the_section() {
    let (mut d, mut ids, front) = front();
    let (turned, apart) = (
        add(&mut d, &mut ids, section(front), ViewPlace::At([320.0, 60.0]), ViewOverrides::default()),
        add(&mut d, &mut ids, section(front), ViewPlace::At([320.0, 90.0]), ViewOverrides::default()),
    );
    let old = file(&d);
    assert!(old.get("cut_only_sections").is_none());
    let whole = Drawing::from_value(old).unwrap();
    assert_eq!((whole.cut_only(turned), whole.resolve_view(turned).unwrap().cut.unwrap().faces_only), (None, None));

    d.cut_only_sections.insert(HatchedSection(turned), CutOnly::Revolved);
    d.cut_only_sections.insert(HatchedSection(apart), CutOnly::Removed);
    d.validate().unwrap();
    let text = d.to_json().unwrap();
    assert_eq!(file(&d)["cut_only_sections"], json!({ids::encode(turned): "revolved", ids::encode(apart): "removed"}));
    for read in [Drawing::from_json(&text).unwrap(), Drawing::from_value(file(&d)).unwrap()] {
        for (view, only) in [(turned, CutOnly::Revolved), (apart, CutOnly::Removed)] {
            let cut = read.resolve_view(view).unwrap().cut.unwrap();
            assert_eq!(cut.revolved(), only == CutOnly::Revolved);
            assert_eq!(cut.faces_only, Some(CutFaceView { place: only, parent_cut: None }));
        }
        assert_eq!(read.to_json().unwrap(), text);
    }

    let why = refused(&d, |v| v["cut_only_sections"] = json!({ids::encode(front): "removed"}));
    assert!(why.contains("only a section view can show its cut faces alone"), "{why}");
    let why = refused(&d, |v| v["cut_only_sections"] = json!({ids::encode(turned): "sideways"}));
    assert!(why.contains("sideways"), "{why}");
    let half = CuttingLine::new(SectionKind::Half, vec![Vec2::new(-30.0, 5.0), Vec2::new(0.0, 5.0), Vec2::new(0.0, 30.0)], ArrowSide::Right);
    let mut bent = d.clone();
    view_mut(&mut bent, apart).kind = ViewKind::Section { parent: front, line: half.unwrap() };
    let why = bent.validate().unwrap_err().to_string();
    assert!(why.contains("a removed section has a straight cutting line"), "{why}");

    d.remove_objects(&d.with_contents(vec![turned]));
    d.validate().unwrap();
    assert_eq!(d.cut_only_sections.len(), 1);
    d.remove_objects(&d.with_contents(vec![apart]));
    d.validate().unwrap();
    assert!(file(&d).get("cut_only_sections").is_none());
}

/// A cropped section (#33382) saves its region and border by view id, outside the views, so a file with
/// none keeps its bytes. The section alone resolves with the region, no view made from it, and the crop
/// leaves with the section. Only a section view that isn't turned takes one.
#[test]
fn section_crops_round_trip_by_view_id_and_leave_with_the_section() {
    let (mut d, mut ids, front) = front();
    let cut = add(&mut d, &mut ids, section(front), ViewPlace::At([320.0, 60.0]), ViewOverrides::default());
    let boundary = DetailBoundary::Circle { centre: [1.0, 2.0], radius: 3.0 };
    let own = ViewOverrides { scale: Some("2:1".parse().unwrap()), ..ViewOverrides::default() };
    let detail = add(&mut d, &mut ids, ViewKind::Detail { parent: cut, boundary, border: false }, ViewPlace::At([200.0, 60.0]), own);
    let old = file(&d);
    assert!(old.get("section_crops").is_none());
    assert_eq!(Drawing::from_value(old).unwrap().resolve_view(cut).unwrap().region(), None);

    let region = DetailBoundary::Rectangle { min: [-10.0, 0.0], max: [30.0, 20.0] };
    d.section_crops.insert(HatchedSection(cut), SectionCrop { region, border: true });
    d.validate().unwrap();
    let text = d.to_json().unwrap();
    let saved = json!({"region": {"rectangle": {"min": [-10.0, 0.0], "max": [30.0, 20.0]}}, "border": true});
    assert_eq!(file(&d)["section_crops"], json!({ids::encode(cut): saved}));
    for read in [Drawing::from_json(&text).unwrap(), Drawing::from_value(file(&d)).unwrap()] {
        let cropped = read.resolve_view(cut).unwrap();
        assert_eq!((cropped.region(), cropped.border), (Some(region.geometry().unwrap()), true));
        let enlarged = read.resolve_view(detail).unwrap();
        assert_eq!((enlarged.crop, enlarged.region(), enlarged.border), (None, Some(boundary.geometry().unwrap()), false));
        assert_eq!(read.to_json().unwrap(), text);
    }

    let why = refused(&d, |v| v["section_crops"] = json!({ids::encode(front): {"region": {"circle": {"centre": [0, 0], "radius": 5}}}}));
    assert!(why.contains("only a section view can be cropped"), "{why}");
    let why = refused(&d, |v| v["section_crops"] = json!({ids::encode(cut): {"region": {"circle": {"centre": [0, 0], "radius": 0}}}}));
    assert!(why.contains("a section view's crop"), "{why}");
    let mut turned = d.clone();
    view_mut(&mut turned, cut).rotation = 90.0;
    let why = turned.validate().unwrap_err().to_string();
    assert!(why.contains("a cropped view turned on its sheet"), "{why}");

    // The detail goes with the section it enlarges.
    let mut both = vec![cut, detail];
    both.sort_unstable();
    d.remove_objects(&d.with_contents(both));
    d.validate().unwrap();
    assert!(file(&d).get("section_crops").is_none());
}

/// A revolved section is part of its parent's picture (#37702): its centre is its parent's wherever it
/// was saved, it goes along when the parent moves and nowhere by itself, it takes no letter, and it
/// draws the parent's parts at the parent's scale on the parent's sheet. A removed one keeps its place,
/// its letter and a scale of its own. Neither has views made beside it, but a detail of one enlarges it.
#[test]
fn a_revolved_section_stays_with_its_parent_and_a_removed_one_stands_apart() {
    let (mut d, mut id_source, [front, ..]) = three();
    let turned = add(&mut d, &mut id_source, section(front), ViewPlace::At([1.0, 1.0]), ViewOverrides::default());
    let apart = add(&mut d, &mut id_source, section(front), ViewPlace::At([320.0, 60.0]), ViewOverrides::default());
    d.cut_only_sections.insert(HatchedSection(turned), CutOnly::Revolved);
    d.cut_only_sections.insert(HatchedSection(apart), CutOnly::Removed);
    d.validate().unwrap();

    let at = d.view_centre(front).unwrap();
    assert_eq!((d.view_centre(turned).unwrap(), d.view_centre(apart).unwrap()), (at, Vec2::new(320.0, 60.0)));
    let to = at + Vec2::new(12.0, -7.0);
    let moved = d.move_view(front, to, false).unwrap();
    assert!(moved.contains(&turned) && !moved.contains(&apart), "{moved:?}");
    assert_eq!((d.view_centre(turned).unwrap(), d.view_centre(apart).unwrap()), (to, Vec2::new(320.0, 60.0)));
    let why = d.move_view(turned, Vec2::new(50.0, 50.0), true).unwrap_err().to_string();
    assert!(why.contains("a revolved section stays at its cutting line"), "{why}");
    d.move_view(apart, Vec2::new(300.0, 40.0), false).unwrap();
    assert_eq!(d.view_centre(apart).unwrap(), Vec2::new(300.0, 40.0));

    d.give_letter(turned).unwrap();
    d.give_letter(apart).unwrap();
    assert_eq!((letter(&d, turned), letter(&d, apart).as_deref()), (None, Some("A")));
    assert_eq!((d.label_text(turned, &english), d.label_text(apart, &english).as_deref()), (None, Some("A-A")));

    let refused_with = |view: u64, change: &dyn Fn(&mut View)| {
        let mut other = d.clone();
        change(view_mut(&mut other, view));
        other.validate().err().map(|e| e.to_string())
    };
    let scaled = |view: &mut View| view.settings.scale = Some("2:1".parse().unwrap());
    assert!(refused_with(turned, &scaled).is_some_and(|why| why.contains("it takes `scale` from it")));
    assert_eq!(refused_with(apart, &scaled), None);
    let rotated = |view: &mut View| view.rotation = 90.0;
    assert!(refused_with(turned, &rotated).is_some_and(|why| why.contains("no rotation of its own")));
    assert_eq!(refused_with(apart, &rotated), None);

    for view in [turned, apart] {
        for refused in [d.can_project_from(view), d.can_section(view)] {
            assert!(refused.unwrap_err().to_string().contains("a view made from a revolved or removed section"));
        }
        d.can_detail(view).unwrap();
    }
}

/// A revolved section of a section view carries that view's own cut: the parent's middle, which it is
/// placed from, is the middle of what that cut keeps. A detail of one shows the same cut faces.
#[test]
fn a_revolved_section_of_a_section_knows_its_parents_cut() {
    let (mut d, mut ids, front) = front();
    let outer = add(&mut d, &mut ids, section(front), ViewPlace::At([320.0, 60.0]), ViewOverrides::default());
    let inner = add(&mut d, &mut ids, section(outer), ViewPlace::At([320.0, 60.0]), ViewOverrides::default());
    d.cut_only_sections.insert(HatchedSection(inner), CutOnly::Revolved);
    d.validate().unwrap();
    let only = d.resolve_view(inner).unwrap().cut.unwrap().faces_only.unwrap();
    assert_eq!(only.parent_cut.as_deref(), d.resolve_view(outer).unwrap().cut.as_ref());
    d.cut_only_sections.insert(HatchedSection(inner), CutOnly::Removed);
    let only = d.resolve_view(inner).unwrap().cut.unwrap().faces_only.unwrap();
    assert_eq!(only.parent_cut, None, "a removed one is placed at a point");
}

/// A section's label is named by its cutting line (ISO 128-30, #26386): its letter reads twice about a
/// dash (`A-A`), the words a made label carries are not its name and print as none, and words of its own
/// print before it; hiding the label hides it all, its letter stays given.
#[test]
fn a_sections_label_reads_its_letter_twice_about_a_dash() {
    let (mut d, mut id_source, [front, ..]) = three();
    let cut = add(&mut d, &mut id_source, section(front), ViewPlace::At([150.0, 60.0]), ViewOverrides::default());
    d.validate().unwrap();
    d.give_letter(cut).unwrap();
    assert_eq!(d.label_text(cut, &english).as_deref(), Some("A-A"), "its scale is its sheet's, so nothing else reads");
    view_mut(&mut d, cut).label.as_mut().unwrap().words = PaperText::typed("THROUGH THE HOLES");
    assert_eq!(d.label_text(cut, &english).as_deref(), Some("THROUGH THE HOLES A-A"), "words of its own print before it");
    assert_eq!(d.view(cut).unwrap().called(&english).as_deref(), Some("THROUGH THE HOLES A-A"), "what a list calls it is what its label reads");
    view_mut(&mut d, cut).label.as_mut().unwrap().name = "BORE".into();
    assert_eq!(d.label_text(cut, &english).as_deref(), Some("THROUGH THE HOLES A-A\nBORE"));
    view_mut(&mut d, cut).label.as_mut().unwrap().show_letter = false;
    assert_eq!(d.label_text(cut, &english).as_deref(), Some("BORE"), "no letter, nothing to name the cut by");
    let label = view_mut(&mut d, cut).label.as_mut().unwrap();
    (label.show_letter, label.shown) = (true, false);
    assert_eq!((d.label_text(cut, &english), letter(&d, cut).as_deref()), (None, Some("A")), "hidden, its letter kept");
    d.validate().unwrap();
}

/// A section's label saves its cutting line only when it is hidden (#32740). A drawing saved before
/// then marks its sections whose label shows and whose letter is hidden, which drew no line, and no
/// other view; the marks are saved and read back. A build that doesn't know the key sets the marked
/// section aside, opens the rest and keeps the section through a save.
#[test]
fn an_older_drawings_sections_with_a_hidden_letter_keep_their_cutting_line_hidden() {
    let (mut d, mut id_source, [front, _, top]) = three();
    let cuts: Vec<u64> = (0..3)
        .map(|k| add(&mut d, &mut id_source, section(front), ViewPlace::At([100.0 + 50.0 * f64::from(k), 60.0]), ViewOverrides::default()))
        .collect();
    for id in cuts.iter().copied().chain([top]) {
        d.give_letter(id).unwrap();
        view_mut(&mut d, id).label.as_mut().unwrap().show_letter = id == cuts[0];
    }
    view_mut(&mut d, cuts[2]).label.as_mut().unwrap().shown = false;
    let saved = d.to_json().unwrap();
    assert!(!saved.contains("show_cutting_line"), "a line that shows saves nothing: {saved}");

    let mut older: Value = serde_json::from_str(&saved).unwrap();
    let before: Vec<String> = DRAWING.pending_names().into_iter().filter(|name| name != "section-cutting-line-shown").collect();
    older["format_pending"] = json!(before);
    let opened = Drawing::from_json(&older.to_string()).unwrap();
    let line = |id: u64| opened.view(id).unwrap().label.as_ref().unwrap().show_cutting_line;
    assert_eq!([line(cuts[0]), line(cuts[1]), line(cuts[2]), line(top)], [true, false, true, true]);
    let saved = opened.to_json().unwrap();
    assert_eq!(Drawing::from_json(&saved).unwrap(), opened, "saved and read back");

    // As the last release reads the marked section: with a key it doesn't know, in a newer format.
    let mut newer: Value = serde_json::from_str(&saved.replace("show_cutting_line", "a_later_key")).unwrap();
    newer["format"] = json!(DRAWING.format_string(DRAWING.current() + 1));
    let rest = Drawing::from_json(&newer.to_string()).unwrap();
    assert!(rest.view(cuts[1]).is_none(), "the marked section is set aside");
    assert!([front, top, cuts[0], cuts[2]].iter().all(|&id| rest.view(id).is_some()), "the rest opens");
    let kept: Value = serde_json::from_str(&rest.to_json().unwrap()).unwrap();
    assert_eq!(kept["views"], newer["views"], "and the section is kept through a save");
}

/// A section saved by 0.69.0, its label's words the string `VIEW` every made label had, still reads
/// `A-A` on the sheet and in every list (#22084): that word was never printed before a section's
/// letters. Words of its own are, whatever the language, and another view's `VIEW` is.
#[test]
fn a_section_saved_before_built_in_words_reads_its_letters_alone() {
    let mut saved = crate::drawing::tests::saved_by_0_69_0();
    let sheet = saved["sheets"][0]["id"].clone();
    saved["views"] = json!([
        {"id": "1000000000001", "sheet": sheet, "kind": {"base": {"source": "0ev1rq4rt9cxc", "view": "front"}},
         "place": {"at": [120.0, 150.0]}, "settings": {"scale": "1:2"}},
        {"id": "1000000000002", "sheet": sheet, "place": {"at": [300.0, 150.0]},
         "kind": {"section": {"parent": "1000000000001", "line": {"kind": "full", "points": [[-30.0, 5.0], [30.0, 5.0]], "arrows": "right"}}},
         "label": {"letter": "A", "words": "VIEW", "scale_words": "SCALE"}},
        {"id": "1000000000003", "sheet": sheet, "place": {"at": [120.0, 230.0]},
         "kind": {"projected": {"parent": "1000000000001", "side": "above"}},
         "label": {"letter": "B", "words": "VIEW", "scale_words": "SCALE"}}
    ]);
    let read = |saved: &Value| {
        let d = Drawing::from_json(&saved.to_string()).unwrap();
        let [cut, top] = ["1000000000002", "1000000000003"].map(|id| ids::decode(id).unwrap());
        (d.label_text(cut, &english), d.view(cut).unwrap().called(&english), d.label_text(top, &english))
    };
    let some = |text: &str| Some(text.to_string());
    assert_eq!(read(&saved), (some("A-A"), some("A-A"), some("VIEW B")));
    saved["views"][1]["label"]["words"] = json!("CUT");
    assert_eq!(read(&saved), (some("CUT A-A"), some("CUT A-A"), some("VIEW B")));
}

/// A section view keeps its rules on reading: placed at a point, a line that keeps the cutting line's
/// rules, a parent the drawing has, no unknown field.
#[test]
fn a_section_views_rules_are_kept_on_reading() {
    let (mut d, mut id_source, [front, ..]) = three();
    let cut = add(&mut d, &mut id_source, section(front), ViewPlace::At([150.0, 60.0]), ViewOverrides::default());
    d.validate().unwrap();
    let at = file(&d)["views"].as_array().unwrap().iter().position(|view| view["id"] == json!(ids::encode(cut))).unwrap();
    let named = |why: &str| format!("damaged drawing: view {}: {why}", ids::encode(cut));
    assert_eq!(
        refused(&d, |v| v["views"][at]["place"] = json!({"aligned": 40.0})),
        named("a section view is placed at a point: it has no side to line up on")
    );
    let why = refused(&d, |v| v["views"][at]["kind"]["section"]["line"]["points"] = json!([[0.0, 0.0], [0.0, 0.0]]));
    assert!(why.contains("a cutting line's points are at least 0.000001 mm apart"), "{why}");
    let why = refused(&d, |v| v["views"][at]["kind"]["section"]["line"]["kind"] = json!("half"));
    assert!(why.contains("a half section's cutting line has 3 points"), "{why}");
    let gone = ids::encode(99);
    assert_eq!(
        refused(&d, |v| v["views"][at]["kind"]["section"]["parent"] = json!(gone)),
        named(&format!("its parent {gone} isn't one of the drawing's views"))
    );
    assert_ne!(refused(&d, |v| v["views"][at]["kind"]["section"]["side"] = json!("right")), "read");
    assert_eq!(refused(&d, |_| {}), "read");
}

fn pictorial(parent: u64, diagonal: Diagonal) -> ViewKind {
    ViewKind::Pictorial { parent, diagonal, axonometry: Axonometry::Isometric }
}

/// The three views and a pictorial view above right of the front view, placed apart.
fn four() -> (Drawing, IdSource, [u64; 4]) {
    let (mut d, mut id_source, [front, right, top]) = three();
    let iso = add(&mut d, &mut id_source, pictorial(front, Diagonal::AboveRight), ViewPlace::At([60.0, 250.0]), ViewOverrides::default());
    d.validate().unwrap();
    (d, id_source, [front, right, top, iso])
}

/// A pictorial view saves its parent and its diagonal and its point, and reads back as saved, the
/// same bytes. It resolves to the named isometric view above right of the front view in third
/// angle (the corner between the top and right views), and in first angle the same saved view
/// looks from the opposite corner; its scale follows its parent. It is found down its parent's
/// chains, and its centre is its own point, which stays where it is when the parent moves.
#[test]
fn a_pictorial_view_saves_its_parent_and_diagonal_and_resolves_isometric() {
    let (mut d, _, [front, _, _, iso]) = four();
    let [front_id, iso_id] = [front, iso].map(ids::encode);
    let saved = file(&d)["views"].as_array().unwrap().iter().find(|v| v["id"] == json!(iso_id)).cloned().unwrap();
    assert_eq!(saved["kind"], json!({"pictorial": {"parent": front_id, "diagonal": "above_right"}}));
    assert_eq!(saved["place"], json!({"at": [60.0, 250.0]}));
    assert_eq!(saved.get("settings"), None);
    let reopened = Drawing::from_json(&d.to_json().unwrap()).unwrap();
    assert_eq!(reopened, d);
    assert_eq!(reopened.to_json().unwrap(), d.to_json().unwrap());

    let resolved = d.resolve_view(iso).unwrap();
    assert_eq!(resolved.basis, NamedView::IsoFrontRight.basis());
    assert_eq!((resolved.scale.value.to_string(), resolved.scale.set_by), ("1:2".to_string(), SetBy::Parent(front)));
    d.projection = Projection::First;
    let first = d.resolve_view(iso).unwrap().basis;
    assert_eq!(first, pictorial_basis(&NamedView::Front.basis(), (1.0, 1.0), Projection::First, Axonometry::Isometric).unwrap());
    assert_ne!(first, NamedView::IsoFrontRight.basis());
    d.projection = Projection::Third;

    let set = |ids: &[u64]| ids.iter().copied().collect::<BTreeSet<u64>>();
    assert!(d.with_projected(&set(&[front])).contains(&iso));
    assert_eq!(d.with_projected(&set(&[iso])), set(&[iso]));
    assert_eq!(d.view_centre(iso).unwrap(), Vec2::new(60.0, 250.0));
    view_mut(&mut d, front).place = ViewPlace::At([100.0, 100.0]);
    assert_eq!(d.view_centre(iso).unwrap(), Vec2::new(60.0, 250.0));
}

/// A detail view saves its border only when it has one (#25423): an older drawing's detail has none,
/// and reads back the same bytes; one with a border reads back as saved. Anything but true or false
/// is refused.
#[test]
fn a_detail_views_border_is_saved_when_it_has_one() {
    let (mut d, mut id_source, front) = front();
    let boundary = DetailBoundary::Circle { centre: [0.0, 0.0], radius: 5.0 };
    let kind = ViewKind::Detail { parent: front, boundary, border: false };
    let detail = add(&mut d, &mut id_source, kind, ViewPlace::At([300.0, 100.0]), scaled("2:1"));
    d.validate().unwrap();
    let front_id = ids::encode(front);
    let at = d.views.iter().position(|v| v.id == detail).unwrap();
    let saved = |d: &Drawing| file(d)["views"][at]["kind"].clone();
    let circle = json!({"circle": {"centre": [0.0, 0.0], "radius": 5.0}});
    assert_eq!(saved(&d), json!({"detail": {"parent": front_id, "boundary": circle}}));
    view_mut(&mut d, detail).kind = ViewKind::Detail { parent: front, boundary, border: true };
    assert_eq!(saved(&d), json!({"detail": {"parent": front_id, "boundary": circle, "border": true}}));
    let reopened = Drawing::from_json(&d.to_json().unwrap()).unwrap();
    assert_eq!(reopened, d);
    assert_eq!(reopened.to_json().unwrap(), d.to_json().unwrap());
    for bad in [json!(1), json!("yes"), json!(null)] {
        assert_ne!(refused(&d, |v| v["views"][at]["kind"]["detail"]["border"] = bad.clone()), "read", "{bad}");
    }
}

/// A view saves its name only when it has one (#24734), reads back as saved, the same bytes, and a
/// name of more than one line, with a space at either end or longer than its limit is refused.
#[test]
fn a_views_name_is_saved_when_it_has_one() {
    let (mut d, _, front) = front();
    let at = d.views.iter().position(|v| v.id == front).unwrap();
    assert_eq!(file(&d)["views"][at].get("name"), None, "no name, none written");
    view_mut(&mut d, front).name = "Lifting beam side".into();
    assert_eq!(file(&d)["views"][at]["name"], json!("Lifting beam side"));
    let reopened = Drawing::from_json(&d.to_json().unwrap()).unwrap();
    assert_eq!(reopened, d);
    assert_eq!(reopened.to_json().unwrap(), d.to_json().unwrap());
    let longest = "é".repeat(MAX_VIEW_NAME_BYTES / 2);
    assert_eq!(refused(&d, |v| v["views"][at]["name"] = json!(longest)), "read", "at most its limit in bytes");
    for bad in [json!("two\nlines"), json!("a\ttab"), json!(" spaced"), json!("spaced "), json!("x".repeat(MAX_VIEW_NAME_BYTES + 1)), json!(1)] {
        assert_ne!(refused(&d, |v| v["views"][at]["name"] = bad.clone()), "read", "{bad}");
    }
}

/// A pictorial view saves its axonometry only when it isn't isometric (an older drawing's pictorial
/// view is isometric): `"dimetric"` and `{"scales": [x, y, depth]}` read back as saved, the same
/// bytes, and resolve to `pictorial_basis` in that axonometry. An unknown axonometry, scales that
/// aren't three, or scales no view shows are refused, the last with the size that fits. So are
/// scales whose corner has no horizontal (1 : 1e-300 : 1), on reading and in memory, before such a
/// view is ever drawn.
#[test]
fn a_pictorial_views_axonometry_is_saved_when_not_isometric() {
    let (mut d, _, [front, _, _, iso]) = four();
    let [front_id, iso_id] = [front, iso].map(ids::encode);
    let saved = |d: &Drawing| file(d)["views"].as_array().unwrap().iter().find(|v| v["id"] == json!(iso_id)).cloned().unwrap()["kind"].clone();
    assert_eq!(saved(&d), json!({"pictorial": {"parent": front_id, "diagonal": "above_right"}}));
    for (axonometry, written) in
        [(Axonometry::Dimetric, json!("dimetric")), (Axonometry::Scales([1.0, 0.9, 0.6]), json!({"scales": [1.0, 0.9, 0.6]}))]
    {
        view_mut(&mut d, iso).kind = ViewKind::Pictorial { parent: front, diagonal: Diagonal::AboveRight, axonometry };
        d.validate().unwrap();
        assert_eq!(saved(&d), json!({"pictorial": {"parent": front_id, "diagonal": "above_right", "axonometry": written}}));
        let reopened = Drawing::from_json(&d.to_json().unwrap()).unwrap();
        assert_eq!(reopened, d);
        assert_eq!(reopened.to_json().unwrap(), d.to_json().unwrap());
        let want = pictorial_basis(&NamedView::Front.basis(), (1.0, 1.0), Projection::Third, axonometry).unwrap();
        assert_eq!(d.resolve_view(iso).unwrap().basis, want, "{axonometry:?}");
    }
    let at = d.views.iter().position(|v| v.id == iso).unwrap();
    for bad in [
        json!("trimetric"),
        json!("Dimetric"),
        json!({"scales": [1.0, 1.0]}),
        json!({"scales": [1.0, 1.0, 1.0, 1.0]}),
        json!({"corner": [1.0, 1.0, 1.0]}),
    ] {
        assert_ne!(refused(&d, |v| v["views"][at]["kind"]["pictorial"]["axonometry"] = bad.clone()), "read", "{bad}");
    }
    let impossible = refused(&d, |v| v["views"][at]["kind"]["pictorial"]["axonometry"] = json!({"scales": [1.0, 1.0, 1.5]}));
    assert!(
        impossible.contains(&format!("view {iso_id}: no axonometry of scales 1 : 1 : 1.5")) && impossible.contains("at most 1.414"),
        "{impossible}"
    );
    assert_eq!(refused(&d, |v| v["views"][at]["kind"]["pictorial"]["axonometry"] = json!("isometric")), "read");
    let flat = refused(&d, |v| v["views"][at]["kind"]["pictorial"]["axonometry"] = json!({"scales": [1.0, 1e-300, 1.0]}));
    assert!(flat.contains(&format!("view {iso_id}: no view from the corner")) && flat.contains("no horizontal"), "{flat}");
    let axonometry = Axonometry::Scales([1.0, 1e-300, 1.0]);
    view_mut(&mut d, iso).kind = ViewKind::Pictorial { parent: front, diagonal: Diagonal::AboveRight, axonometry };
    assert!(d.validate().unwrap_err().to_string().contains("no horizontal"));
}

/// The record's rules for a pictorial view: it is placed at a point, its parent is one of the
/// drawing's views, and no view, projected, section or pictorial, is made from a pictorial view yet.
#[test]
fn a_pictorial_views_rules_are_kept() {
    let (d, mut id_source, [front, _, _, iso]) = four();
    let why = |d: &Drawing| d.validate().unwrap_err().to_string();
    let mut lined_up = d.clone();
    view_mut(&mut lined_up, iso).place = ViewPlace::Aligned(60.0);
    assert_eq!(why(&lined_up), format!("view {}: a pictorial view is placed at a point: it isn't lined up with its parent", ids::encode(iso)));
    assert_eq!(lined_up.view_centre(iso).unwrap_err().to_string(), format!("pictorial view {} isn't placed at a point", ids::encode(iso)));
    let mut orphan = d.clone();
    view_mut(&mut orphan, iso).kind = pictorial(99, Diagonal::BelowLeft);
    assert_eq!(why(&orphan), format!("view {}: its parent {} isn't one of the drawing's views", ids::encode(iso), ids::encode(99)));
    for kind in [projected(iso, ProjectedSide::Right), section(iso), pictorial(iso, Diagonal::AboveLeft)] {
        let mut from_iso = d.clone();
        let child = add(&mut from_iso, &mut id_source, kind, ViewPlace::At([10.0, 10.0]), ViewOverrides::default());
        assert_eq!(why(&from_iso), format!("view {}: not supported yet: a view projected from a pictorial view", ids::encode(child)));
        assert_eq!(from_iso.can_project_from(iso).unwrap_err().to_string(), "not supported yet: a view projected from a pictorial view");
    }
    assert!(d.can_project_from(front).is_ok());
    assert_eq!(d.can_project_from(99).unwrap_err().to_string(), format!("the drawing has no view {}", ids::encode(99)));
}

/// A pictorial view counts in its chain: one past the deepest is refused as a projected view is,
/// and its parent then has no room for one.
#[test]
fn a_pictorial_view_is_at_most_its_chains_depth() {
    let (mut d, mut id_source, front) = front();
    let mut last = front;
    for _ in 2..MAX_VIEW_DEPTH {
        last = add(&mut d, &mut id_source, projected(last, ProjectedSide::Right), ViewPlace::At([10.0, 10.0]), ViewOverrides::default());
    }
    let mut room = d.clone();
    add(&mut room, &mut id_source, pictorial(last, Diagonal::AboveRight), ViewPlace::At([10.0, 10.0]), ViewOverrides::default());
    room.validate().unwrap();
    let deepest = add(&mut d, &mut id_source, projected(last, ProjectedSide::Right), ViewPlace::At([10.0, 10.0]), ViewOverrides::default());
    assert_eq!(d.can_project_from(deepest).unwrap_err().to_string(), format!("a chain of views is at most {MAX_VIEW_DEPTH} views"));
    let past = add(&mut d, &mut id_source, pictorial(deepest, Diagonal::AboveRight), ViewPlace::At([10.0, 10.0]), ViewOverrides::default());
    assert_eq!(d.validate().unwrap_err().to_string(), format!("view {}: a chain of views is at most {MAX_VIEW_DEPTH} views", ids::encode(past)));
}

/// An offset from the parent's centre gives the nearest of eight directions: a side within 22.5°
/// of its axis (a lined-up view wins the tie on the 22.5° line), else the diagonal of its signs;
/// nothing on the centre or for an offset not finite.
#[test]
fn an_offset_picks_the_nearest_of_eight_directions() {
    use Diagonal::{AboveLeft, AboveRight, BelowLeft, BelowRight};
    use ProjectedSide::{Above, Below, Left, Right};
    let side = |s| Some(Beside::Side(s));
    let diagonal = |d| Some(Beside::Diagonal(d));
    let tie = std::f64::consts::SQRT_2 - 1.0;
    for ((dx, dy), want) in [
        ((80.0, 0.0), side(Right)),
        ((-80.0, 0.0), side(Left)),
        ((0.0, 80.0), side(Above)),
        ((0.0, -80.0), side(Below)),
        ((80.0, 80.0), diagonal(AboveRight)),
        ((-80.0, 80.0), diagonal(AboveLeft)),
        ((80.0, -80.0), diagonal(BelowRight)),
        ((-80.0, -80.0), diagonal(BelowLeft)),
        ((80.0, 33.0), side(Right)),
        ((80.0, 34.0), diagonal(AboveRight)),
        ((33.0, 80.0), side(Above)),
        ((34.0, 80.0), diagonal(AboveRight)),
        ((-33.0, -80.0), side(Below)),
        ((1.0, tie), side(Right)),
        ((tie, -1.0), side(Below)),
        ((1e-300, 0.0), side(Right)),
        ((0.0, 0.0), None),
        ((-0.0, 0.0), None),
        ((f64::NAN, 1.0), None),
        ((1.0, f64::INFINITY), None),
    ] {
        assert_eq!(Beside::of_offset(Vec2::new(dx, dy)), want, "({dx}, {dy})");
    }
}

/// The eight names read and write as plain words, sides and diagonals alike, and each kind of
/// view is named for what it is; other words are refused.
#[test]
fn beside_reads_and_writes_the_eight_names() {
    let names: Vec<Value> = Diagonal::ALL.iter().map(|d| serde_json::to_value(Beside::Diagonal(*d)).unwrap()).collect();
    assert_eq!(names, [json!("above_right"), json!("above_left"), json!("below_right"), json!("below_left")]);
    for side in ProjectedSide::ALL {
        let written = serde_json::to_value(Beside::Side(side)).unwrap();
        assert_eq!(serde_json::from_value::<Beside>(written).unwrap(), Beside::Side(side));
    }
    assert_eq!(serde_json::from_value::<Beside>(json!("below_left")).unwrap(), Beside::Diagonal(Diagonal::BelowLeft));
    for bad in [json!("top"), json!("aboveright"), json!("above-right"), json!(1)] {
        assert!(serde_json::from_value::<Beside>(bad.clone()).is_err(), "{bad}");
    }
    let (d, _, [front, right, _, iso]) = four();
    let named = |id: u64| d.view(id).map(|v| (v.kind.name(), v.kind.beside())).unwrap();
    assert_eq!(named(front), ("base", None));
    assert_eq!(named(right), ("projected", Some(Beside::Side(ProjectedSide::Right))));
    assert_eq!(named(iso), ("pictorial", Some(Beside::Diagonal(Diagonal::AboveRight))));
}

fn auxiliary(parent: u64, toward: [f64; 2]) -> ViewKind {
    ViewKind::Auxiliary { parent, toward }
}

/// The three views and an auxiliary view of the front view toward (0.6, 0.8), placed apart.
fn with_auxiliary() -> (Drawing, IdSource, [u64; 4]) {
    let (mut d, mut id_source, [front, right, top]) = three();
    let aux = add(&mut d, &mut id_source, auxiliary(front, [0.6, 0.8]), ViewPlace::At([260.0, 230.0]), ViewOverrides::default());
    d.validate().unwrap();
    (d, id_source, [front, right, top, aux])
}

/// An auxiliary view saves its parent, its side and its point, and reads back as saved, the same
/// bytes. It resolves to its parent folded toward its side: from that side in third angle, from the
/// side away in first, and toward a side it is that side's projected view. Its scale follows its
/// parent, it is found down its parent's chains, its centre is its own point, and it names itself
/// with no place of the eight. An auxiliary view of an auxiliary view resolves down its chain.
#[test]
fn an_auxiliary_view_saves_its_side_and_resolves_folded() {
    let (mut d, mut id_source, [front, _, _, aux]) = with_auxiliary();
    let [front_id, aux_id] = [front, aux].map(ids::encode);
    let saved = file(&d)["views"].as_array().unwrap().iter().find(|v| v["id"] == json!(aux_id)).cloned().unwrap();
    assert_eq!(saved["kind"], json!({"auxiliary": {"parent": front_id, "toward": [0.6, 0.8]}}));
    assert_eq!((saved["place"].clone(), saved.get("settings")), (json!({"at": [260.0, 230.0]}), None));
    let reopened = Drawing::from_json(&d.to_json().unwrap()).unwrap();
    assert_eq!(reopened, d);
    assert_eq!(reopened.to_json().unwrap(), d.to_json().unwrap());

    let front_basis = NamedView::Front.basis();
    let resolved = d.resolve_view(aux).unwrap();
    assert_eq!(resolved.basis, auxiliary_basis(&front_basis, Vec2::new(0.6, 0.8), Projection::Third).unwrap());
    assert_eq!((resolved.scale.value.to_string(), resolved.scale.set_by), ("1:2".to_string(), SetBy::Parent(front)));
    d.projection = Projection::First;
    let first = d.resolve_view(aux).unwrap().basis;
    assert_eq!(first, auxiliary_basis(&front_basis, Vec2::new(0.6, 0.8), Projection::First).unwrap());
    assert_ne!(first, resolved.basis);
    d.projection = Projection::Third;
    view_mut(&mut d, aux).kind = auxiliary(front, [1.0, 0.0]);
    assert_eq!(d.resolve_view(aux).unwrap().basis, NamedView::Right.basis(), "toward the right, the right view");
    view_mut(&mut d, aux).kind = auxiliary(front, [0.6, 0.8]);

    let set = |ids: &[u64]| ids.iter().copied().collect::<BTreeSet<u64>>();
    assert!(d.with_projected(&set(&[front])).contains(&aux));
    assert_eq!(d.view_centre(aux).unwrap(), Vec2::new(260.0, 230.0));
    view_mut(&mut d, front).place = ViewPlace::At([100.0, 100.0]);
    assert_eq!(d.view_centre(aux).unwrap(), Vec2::new(260.0, 230.0), "placed apart, it stays");
    assert_eq!(d.view(aux).map(|v| (v.kind.name(), v.kind.beside(), v.kind.parent())), Some(("auxiliary", None, Some(front))));

    let second = add(&mut d, &mut id_source, auxiliary(aux, [0.0, -1.0]), ViewPlace::At([300.0, 100.0]), ViewOverrides::default());
    d.validate().unwrap();
    let folded_twice = auxiliary_basis(&resolved.basis, Vec2::new(0.0, -1.0), Projection::Third).unwrap();
    assert_eq!(d.resolve_view(second).unwrap().basis, folded_twice);
}

/// The record's rules for an auxiliary view: it is placed at a point; its side is a direction of
/// about unit length (each number finite and at most 1 either way, one at least 0.5), in the file as
/// in an edit; its parent is one of the drawing's views and not a pictorial view; and it counts in
/// its chain, which is at most [`MAX_VIEW_DEPTH`] views.
#[test]
fn an_auxiliary_views_rules_are_kept() {
    let (d, mut id_source, [front, _, _, aux]) = with_auxiliary();
    let why = |d: &Drawing| d.validate().unwrap_err().to_string();
    let mut lined_up = d.clone();
    view_mut(&mut lined_up, aux).place = ViewPlace::Aligned(60.0);
    assert_eq!(why(&lined_up), format!("view {}: an auxiliary view is placed at a point: it isn't lined up with its parent", ids::encode(aux)));
    assert_eq!(lined_up.view_centre(aux).unwrap_err().to_string(), format!("auxiliary view {} isn't placed at a point", ids::encode(aux)));
    let rule = "an auxiliary view's toward is a direction of about unit length: each number at most 1 either way, one at least 0.5";
    for toward in [[0.0, 0.0], [0.4, 0.4], [1.5, 0.0], [0.6, -1.000_001], [f64::NAN, 1.0], [1.0, f64::INFINITY], [-0.499, 0.0]] {
        let mut bad = d.clone();
        view_mut(&mut bad, aux).kind = auxiliary(front, toward);
        assert_eq!(why(&bad), format!("view {}: {rule}", ids::encode(aux)), "{toward:?}");
    }
    for toward in [[0.5, 0.0], [-1.0, 1.0], [0.0, -0.5], [-0.0, 1.0]] {
        let mut good = d.clone();
        view_mut(&mut good, aux).kind = auxiliary(front, toward);
        good.validate().unwrap();
    }
    let read = refused(&d, |v| {
        let views = v["views"].as_array_mut().unwrap();
        let saved = views.iter_mut().find(|view| view["id"] == json!(ids::encode(aux))).unwrap();
        saved["kind"]["auxiliary"]["toward"] = json!([2.0, 0.0]);
    });
    assert!(read.contains(rule), "{read}");
    let mut orphan = d.clone();
    view_mut(&mut orphan, aux).kind = auxiliary(99, [1.0, 0.0]);
    assert_eq!(why(&orphan), format!("view {}: its parent {} isn't one of the drawing's views", ids::encode(aux), ids::encode(99)));
    let mut from_iso = d.clone();
    let iso = add(&mut from_iso, &mut id_source, pictorial(front, Diagonal::AboveRight), ViewPlace::At([60.0, 250.0]), ViewOverrides::default());
    let child = add(&mut from_iso, &mut id_source, auxiliary(iso, [1.0, 0.0]), ViewPlace::At([10.0, 10.0]), ViewOverrides::default());
    assert_eq!(why(&from_iso), format!("view {}: not supported yet: a view projected from a pictorial view", ids::encode(child)));

    let (mut deep, mut id_source, front) = self::front();
    let mut last = front;
    for _ in 1..MAX_VIEW_DEPTH {
        last = add(&mut deep, &mut id_source, auxiliary(last, [0.0, 1.0]), ViewPlace::At([10.0, 10.0]), ViewOverrides::default());
    }
    deep.validate().unwrap();
    assert_eq!(deep.can_project_from(last).unwrap_err().to_string(), format!("a chain of views is at most {MAX_VIEW_DEPTH} views"));
    let past = add(&mut deep, &mut id_source, auxiliary(last, [0.0, 1.0]), ViewPlace::At([10.0, 10.0]), ViewOverrides::default());
    assert_eq!(deep.validate().unwrap_err().to_string(), format!("view {}: a chain of views is at most {MAX_VIEW_DEPTH} views", ids::encode(past)));
}
/// A drawing with a flat pattern view of body `Plate` at 1:1, placed at (300, 150) and turned
/// `turn`, beside the front view, and the flat view's id.
fn flat(turn: QuarterTurn) -> (Drawing, IdSource, u64) {
    let (mut d, mut id_source, _) = front();
    let source = d.sources[0].id;
    let kind = ViewKind::Flat { source, body: "Plate".into(), turn };
    let id = add(&mut d, &mut id_source, kind, ViewPlace::At([300.0, 150.0]), scaled("1:1"));
    d.validate().unwrap();
    (d, id_source, id)
}

/// A flat pattern view saves its source, its body and its quarter turn, in degrees, and reads back as
/// saved. It resolves to its turn's basis with its body and turn, a base view to none, and its centre
/// is its place.
#[test]
fn a_flat_view_saves_its_body_and_turn_and_resolves_to_its_basis() {
    let (d, _, id) = flat(QuarterTurn::Quarter);
    let v = file(&d);
    let saved = v["views"].as_array().unwrap().iter().find(|view| view["id"] == json!(ids::encode(id))).unwrap();
    let source = ids::encode(d.sources[0].id);
    assert_eq!(saved["kind"], json!({"flat": {"source": source, "body": "Plate", "turn": 90}}));
    assert_eq!(Drawing::from_json(&d.to_json().unwrap()).unwrap(), d);
    let resolved = d.resolve_view(id).unwrap();
    assert_eq!(resolved.basis, QuarterTurn::Quarter.basis());
    assert_eq!(resolved.flat, Some(FlatOf { body: "Plate".into(), turn: QuarterTurn::Quarter }));
    let base = d.views.iter().find(|v| matches!(v.kind, ViewKind::Base { .. })).unwrap().id;
    assert_eq!(d.resolve_view(base).unwrap().flat, None);
    assert_eq!(d.view_centre(id).unwrap(), Vec2::new(300.0, 150.0));
}

/// A flat view's rules, saved or made: its body is 1 to 255 bytes with no control characters, its turn
/// a quarter turn, it has a scale and is placed at a point, and no view of any kind is made from it yet.
#[test]
fn a_flat_view_keeps_its_rules() {
    let (d, mut id_source, id) = flat(QuarterTurn::None);
    let at = file(&d)["views"].as_array().unwrap().iter().position(|view| view["id"] == json!(ids::encode(id))).unwrap();
    let edits: [(fn(&mut Value), &str); 6] = [
        (|view| view["kind"]["flat"]["body"] = json!(""), "body is 1 to 255 bytes"),
        (|view| view["kind"]["flat"]["body"] = json!("Pl\u{7}ate"), "no control characters"),
        (|view| view["kind"]["flat"]["body"] = json!("x".repeat(256)), "body is 1 to 255 bytes"),
        (|view| view["kind"]["flat"]["turn"] = json!(45), "0, 90, 180 or 270"),
        (|view| view["settings"] = json!({}), "a flat pattern view has a scale"),
        (|view| view["place"] = json!({"aligned": 10.0}), "a flat pattern view is placed at a point"),
    ];
    for (edit, why) in edits {
        let error = refused(&d, |v| edit(&mut v["views"][at]));
        assert!(error.contains(why), "{why}: {error}");
    }
    let refusal = "not supported yet: a view made from a flat pattern view";
    assert_eq!(d.can_project_from(id).unwrap_err().to_string(), refusal);
    let at = ViewPlace::At([450.0, 150.0]);
    let kinds = [
        (projected(id, ProjectedSide::Right), ViewPlace::Aligned(450.0)),
        (section(id), at),
        (pictorial(id, Diagonal::AboveRight), at),
        (auxiliary(id, [1.0, 0.0]), at),
    ];
    for (kind, place) in kinds {
        let mut made_from = d.clone();
        add(&mut made_from, &mut id_source, kind, place, ViewOverrides::default());
        let error = made_from.validate().unwrap_err().to_string();
        assert!(error.contains(refusal), "{error}");
    }
}

/// A flat pattern turned in quarter turns maps its points exactly: the corner (100, 0) of a flat
/// lands at (100, 0), (0, 100), (-100, 0) and (0, -100), turned anticlockwise on paper, with no
/// rounding, and each basis is orthonormal.
#[test]
fn a_quarter_turn_maps_a_flat_exactly() {
    let want = [Vec2::new(100.0, 0.0), Vec2::new(0.0, 100.0), Vec2::new(-100.0, 0.0), Vec2::new(0.0, -100.0)];
    for (turn, want) in QuarterTurn::ALL.into_iter().zip(want) {
        let basis = turn.basis();
        solidcraft_geom::section::validate_plane(&basis).unwrap();
        assert_eq!(basis.to_local(Vec3::new(100.0, 0.0, 0.0)), want, "{turn:?}");
    }
}

/// A turn is saved as its degrees, and read only as 0, 90, 180 or 270.
#[test]
fn a_quarter_turn_is_saved_as_its_degrees() {
    for (turn, degrees) in QuarterTurn::ALL.into_iter().zip([0, 90, 180, 270]) {
        assert_eq!(serde_json::to_value(turn).unwrap(), json!(degrees));
        assert_eq!(serde_json::from_value::<QuarterTurn>(json!(degrees)).unwrap(), turn);
    }
    for bad in [json!(45), json!(-90), json!(360), json!("90"), json!(90.5), json!(null)] {
        assert!(serde_json::from_value::<QuarterTurn>(bad.clone()).is_err(), "{bad}");
    }
}

/// A view turned on its sheet (#13044) saves its rotation, and nothing when unturned; it reads back as
/// saved, the same bytes. Its basis stays the model's, which its dimensions measure on and its children
/// fold from, so a view made from it resolves as before it turned; what it draws through is its basis
/// turned anticlockwise on paper by the angle, and unturned that is its basis bit for bit.
#[test]
fn a_turned_view_draws_turned_and_its_children_dont() {
    let (mut d, mut id_source, [front, _, top]) = three();
    let below = add(&mut d, &mut id_source, projected(top, ProjectedSide::Below), ViewPlace::At([320.0, 80.0]), ViewOverrides::default());
    let [top_before, below_before] = [top, below].map(|id| d.resolve_view(id).unwrap().basis);
    view_mut(&mut d, top).rotation = 30.0;
    d.validate().unwrap();
    let v = file(&d);
    let saved = |id: u64| v["views"].as_array().unwrap().iter().find(|view| view["id"] == json!(ids::encode(id))).cloned().unwrap();
    assert_eq!(saved(top)["rotation"], json!(30.0));
    assert_eq!(saved(front).get("rotation"), None, "unturned: not written");
    let reopened = Drawing::from_json(&d.to_json().unwrap()).unwrap();
    assert_eq!(reopened, d);
    assert_eq!(reopened.to_json().unwrap(), d.to_json().unwrap());

    let turned = d.resolve_view(top).unwrap();
    assert_eq!((turned.basis, turned.rotation), (top_before, 30.0), "the model's basis");
    assert_eq!(d.resolve_view(below).unwrap().basis, below_before, "its child folds from the model's basis");
    assert_eq!(d.resolve_view(below).unwrap().rotation, 0.0, "a turn isn't inherited");
    let drawn = turned.drawn();
    solidcraft_geom::section::validate_plane(&drawn).unwrap();
    let p = Vec3::new(12.0, -7.0, 31.0);
    let (unturned, (sin, cos)) = (turned.basis.to_local(p), 30f64.to_radians().det_sin_cos());
    let want = Vec2::new(unturned.x * cos - unturned.y * sin, unturned.x * sin + unturned.y * cos);
    assert!(drawn.to_local(p).dist(want) < 1e-12, "{:?} vs {want:?}", drawn.to_local(p));
    let front = d.resolve_view(front).unwrap();
    assert_eq!(front.drawn(), front.basis, "unturned: its basis itself");
}

/// A view turned a quarter turn draws on exact axes, as a flat pattern's quarter turn does: the point
/// 100 along its basis's x lands at (0, 100), (-100, 0) and (0, -100), with no rounding.
#[test]
fn a_quarter_turned_view_draws_on_exact_axes() {
    let (mut d, _, [_, _, top]) = three();
    let along_x = d.resolve_view(top).unwrap().basis;
    let p = along_x.origin + along_x.x * 100.0;
    for (degrees, want) in [(90.0, Vec2::new(0.0, 100.0)), (180.0, Vec2::new(-100.0, 0.0)), (270.0, Vec2::new(0.0, -100.0))] {
        view_mut(&mut d, top).rotation = degrees;
        let drawn = d.resolve_view(top).unwrap().drawn();
        solidcraft_geom::section::validate_plane(&drawn).unwrap();
        assert_eq!(drawn.to_local(p), want, "{degrees}");
    }
}

/// A turn's rules, saved or made: 0 up to 360 degrees; a turned view is placed at a point, as it no
/// longer lines up; no view lines up with a turned view; and no section or auxiliary view is made from
/// a turned view yet, as their lines and sides are drawn on its paper. Projected views placed apart and
/// pictorial views are made from it.
#[test]
fn a_turned_views_rules_are_kept() {
    let (mut d, mut id_source, [front, right, top]) = three();
    let at = |d: &Drawing, id: u64| file(d)["views"].as_array().unwrap().iter().position(|view| view["id"] == json!(ids::encode(id))).unwrap();
    let top_at = at(&d, top);
    // (A number past the reader's range, such as 1e308, is refused before the view's rules.)
    // Off the 0.01° steps too: 359.999 would read 360° and 0.001 would read 0°.
    for bad in [json!(-1.0), json!(360.0), json!(400.0), json!(1e6), json!(359.999), json!(0.001), json!(30.005)] {
        let error = refused(&d, |v| v["views"][top_at]["rotation"] = bad.clone());
        assert!(error.contains("its rotation is 0 up to 360 degrees, kept to 0.01°"), "{bad}: {error}");
    }
    for good in [30.0, 22.5, 359.99, 0.01] {
        let mut v = file(&d);
        v["views"][top_at]["rotation"] = json!(good);
        let read = Drawing::from_json(&v.to_string()).unwrap_or_else(|e| panic!("{good}: {e}"));
        assert_eq!(read.view(top).unwrap().rotation, good);
    }
    assert!(refused(&d, |v| v["views"][top_at]["rotation"] = json!("30")).contains("invalid type"));
    let why = |d: &Drawing| d.validate().unwrap_err().to_string();
    let mut lined_up = d.clone();
    view_mut(&mut lined_up, right).rotation = 90.0;
    assert_eq!(why(&lined_up), format!("view {}: a turned view is placed at a point: it no longer lines up with its parent", ids::encode(right)));
    let mut parent_turned = d.clone();
    view_mut(&mut parent_turned, front).rotation = 90.0;
    assert_eq!(why(&parent_turned), format!("view {}: a view lined up with its parent: its parent isn't turned", ids::encode(right)));

    view_mut(&mut d, top).rotation = 45.0;
    let refusal = "not supported yet: a section, auxiliary, looking or detail view of a turned view";
    assert_eq!(d.can_section(top).unwrap_err().to_string(), refusal);
    assert!(d.can_section(front).is_ok());
    for kind in [section(top), auxiliary(top, [1.0, 0.0])] {
        let mut made = d.clone();
        let child = add(&mut made, &mut id_source, kind, ViewPlace::At([60.0, 60.0]), ViewOverrides::default());
        assert_eq!(why(&made), format!("view {}: {refusal}", ids::encode(child)));
    }
    // A view looking along a reference draws its side on the parent's paper too, as an auxiliary view does.
    let mut looking = d.clone();
    let kind = ViewKind::Looking { parent: top, toward: [1.0, 0.0], look: [0.0, 0.0, -1.0] };
    let child = add(&mut looking, &mut id_source, kind, ViewPlace::At([60.0, 60.0]), ViewOverrides::default());
    assert_eq!(why(&looking), format!("view {}: {refusal}", ids::encode(child)));
    for kind in [projected(top, ProjectedSide::Left), pictorial(top, Diagonal::AboveLeft)] {
        let mut made = d.clone();
        add(&mut made, &mut id_source, kind, ViewPlace::At([60.0, 60.0]), ViewOverrides::default());
        made.validate().unwrap();
    }
}

/// A turned view needs its letter, a base view too, as nothing else on the sheet says it is turned; its
/// label reads its angle after its letter (`VIEW A 30°`), to two decimals at most, and alone when its
/// letter is hidden.
#[test]
fn a_turned_views_label_reads_its_angle() {
    let (mut d, _, [front, _, top]) = three();
    d.give_letter(top).unwrap();
    view_mut(&mut d, top).rotation = 30.0;
    assert_eq!(d.label_text(top, &english).as_deref(), Some("VIEW A 30°"));
    view_mut(&mut d, top).rotation = 22.5;
    assert_eq!(d.label_text(top, &english).as_deref(), Some("VIEW A 22.5°"));
    view_mut(&mut d, top).rotation = 1.0 / 3.0;
    assert_eq!(d.label_text(top, &english).as_deref(), Some("VIEW A 0.33°"));
    view_mut(&mut d, top).label.as_mut().unwrap().show_letter = false;
    assert_eq!(d.label_text(top, &english).as_deref(), Some("0.33°"));

    assert!(!d.view(front).unwrap().needs_letter());
    view_mut(&mut d, front).rotation = 90.0;
    assert!(d.view(front).unwrap().needs_letter(), "a turned base view");
    d.give_letter(front).unwrap();
    assert_eq!(d.label_text(front, &english).as_deref(), Some("VIEW B 90°"));
    // Its turn takes the drawing's decimal mark, its profile's (#19884): a French drawing keeps the
    // point its profile writes, and a profile that writes a comma turns it; its letter never changes.
    view_mut(&mut d, top).rotation = 22.5;
    view_mut(&mut d, top).label.as_mut().unwrap().show_letter = true;
    d.language = "fr".into();
    assert_eq!(d.label_text(top, &english).as_deref(), Some("VIEW A 22.5°"));
    d.drafting_profile = crate::drafting_profile::DraftingProfile::library().into_iter().find(|p| p.id == "iso_129_1");
    assert_eq!(d.label_text(top, &english).as_deref(), Some("VIEW A 22,5°"));
}

/// A flat pattern view's label never gives its turn (#23254): a blank has no natural orientation, so
/// a flat pattern view turned 14.63° reads as an unturned one, and the turn alone doesn't make it need
/// a letter. A base view turned as far still reads its angle.
#[test]
fn a_flat_pattern_views_label_never_reads_its_turn() {
    let (mut d, _, flat_view) = flat(QuarterTurn::None);
    let base = d.views.iter().find(|view| matches!(view.kind, ViewKind::Base { .. })).unwrap().id;
    let unturned = (d.view(flat_view).unwrap().needs_letter(), d.label_text(flat_view, &english));
    view_mut(&mut d, flat_view).rotation = 14.63;
    view_mut(&mut d, base).rotation = 14.63;
    assert!(!d.view(flat_view).unwrap().shows_turn());
    assert_eq!((d.view(flat_view).unwrap().needs_letter(), d.label_text(flat_view, &english)), unturned);
    d.give_letter(flat_view).unwrap();
    assert!(d.label_text(flat_view, &english).is_none_or(|label| !label.contains('°')), "{:?}", d.label_text(flat_view, &english));
    assert!(d.view(base).unwrap().shows_turn());
    d.give_letter(base).unwrap();
    assert_eq!(d.label_text(base, &english).as_deref(), Some("VIEW A 14.63°"));
    d.validate().unwrap();
}

/// A view's hidden bodies (#22107) save in its settings as `{path, body}`, a left-out `path` reading
/// as `[]`, follow down its chain until a view sets its own (`[]` hides none), and read back as the
/// same bytes. A drawing saved before them reads unchanged and saves no `hide_bodies`. Their limits
/// are kept on reading, at each side of each.
#[test]
fn hidden_bodies_follow_their_chain_and_keep_their_limits() {
    let (mut d, _, [front, right, top]) = three();
    let older = d.to_json().unwrap();
    assert!(!older.contains("hide_bodies"));
    assert_eq!(Drawing::from_json(&older).unwrap().to_json().unwrap(), older);
    let none = d.resolve_view(top).unwrap();
    assert_eq!((none.hide_bodies.value, none.hide_bodies.set_by), (None, SetBy::Default));
    let bodies: HiddenBodies = vec![HiddenBody { path: vec![], body: "Door".into() }, HiddenBody { path: vec![7, 8], body: "Shelf".into() }].into();
    view_mut(&mut d, front).settings.hide_bodies = Some(bodies.clone());
    d.validate().unwrap();
    let followed = d.resolve_view(top).unwrap();
    assert_eq!((followed.hide_bodies.value, followed.hide_bodies.set_by), (Some(bodies.clone()), SetBy::Parent(front)));
    view_mut(&mut d, right).settings.hide_bodies = Some(Vec::new().into());
    let own = d.resolve_view(top).unwrap();
    assert_eq!((own.hide_bodies.value.as_deref().map(<[HiddenBody]>::len), own.hide_bodies.set_by), (Some(0), SetBy::Parent(right)));
    let v = file(&d);
    let at = v["views"].as_array().unwrap().iter().position(|view| view["id"] == json!(ids::encode(front))).unwrap();
    assert_eq!(v["views"][at]["settings"]["hide_bodies"], json!([{"path": [], "body": "Door"}, {"path": [7, 8], "body": "Shelf"}]));
    let reopened = Drawing::from_json(&d.to_json().unwrap()).unwrap();
    assert_eq!(reopened, d);
    assert_eq!(reopened.to_json().unwrap(), d.to_json().unwrap());

    let with = |bodies: Value| refused(&d, |v| v["views"][at]["settings"]["hide_bodies"] = bodies);
    let many = |n: usize, ids: usize| json!(vec![json!({"path": vec![1u64; ids], "body": "B"}); n]);
    let cases = [
        (json!([{"body": "Door"}]), "read"),
        (many(1000, 4), "read"),
        (many(1001, 0), "at most 1000 bodies in hide_bodies"),
        (many(64, 64), "read"),
        (json!([vec![json!({"path": vec![1u64; 64], "body": "B"}); 64], vec![json!({"path": [1], "body": "B"})]].concat()), "and 4096 ids in all"),
        (json!([{"path": vec![1u64; MAX_PLACEMENT_DEPTH + 1], "body": "B"}]), "a hide_bodies path is 0..64 ids"),
        (json!([{"body": ""}]), "named in 1 to 128 characters"),
        (json!([{"body": "B".repeat(MAX_BODY_NAME)}]), "read"),
        (json!([{"body": "B".repeat(MAX_BODY_NAME + 1)}]), "named in 1 to 128 characters"),
        (json!([{"body": "B", "side": 1}]), "unknown field `side`"),
    ];
    for (bodies, why) in cases {
        let got = with(bodies.clone());
        assert!(got.contains(why), "{bodies}: {got}");
    }
}

/// Switching a detail's shape keeps its centre and size, and a square switches back exactly (#25423).
#[test]
fn a_detail_boundary_switches_shape_keeping_its_centre_and_size() {
    let circle = DetailBoundary::Circle { centre: [5.0, 2.0], radius: 4.0 };
    let square = DetailBoundary::Rectangle { min: [1.0, -2.0], max: [9.0, 6.0] };
    assert_eq!(circle.switched(), square);
    assert_eq!(square.switched(), circle);
    let wide = DetailBoundary::Rectangle { min: [0.0, 0.0], max: [10.0, 4.0] };
    assert_eq!(wide.switched(), DetailBoundary::Circle { centre: [5.0, 2.0], radius: 5.0 });
}

/// A section flipped to look the other way keeps its details round the same model point (#32740),
/// whichever way its line runs, and so do the details of a view projected from it across a level or
/// upright line (across a slanted one that view looks another way); a second flip gives back the
/// regions. A line only moved, or turned another way, leaves them on its plane.
#[test]
fn a_flipped_section_keeps_its_details_round_the_same_model_point() {
    let regions = [DetailBoundary::Circle { centre: [12.0, 4.0], radius: 3.0 }, DetailBoundary::Rectangle { min: [5.0, -2.0], max: [15.0, 8.0] }];
    let middle = |region: DetailBoundary| match region {
        DetailBoundary::Circle { centre, .. } => Vec2::from(centre),
        DetailBoundary::Rectangle { min, max } => (Vec2::from(min) + Vec2::from(max)) * 0.5,
    };
    let size = |region: DetailBoundary| match region {
        DetailBoundary::Circle { radius, .. } => Vec2::new(radius, radius) * 2.0,
        DetailBoundary::Rectangle { min, max } => Vec2::from(max) - Vec2::from(min),
    };
    let line = |a: [f64; 2], b: [f64; 2]| CuttingLine::new(SectionKind::Full, vec![a.into(), b.into()], ArrowSide::Right).unwrap();
    for (a, b) in [([-30.0, 5.0], [30.0, 5.0]), ([7.0, -30.0], [7.0, 30.0]), ([-30.0, -10.0], [30.0, 25.0])] {
        let (mut d, mut id_source, front) = front();
        let kind = ViewKind::Section { parent: front, line: line(a, b) };
        let cut = add(&mut d, &mut id_source, kind, ViewPlace::At([320.0, 60.0]), ViewOverrides::default());
        let side = add(&mut d, &mut id_source, projected(cut, ProjectedSide::Above), ViewPlace::At([320.0, 160.0]), ViewOverrides::default());
        let mut details = Vec::new();
        let slanted = a[0] != b[0] && a[1] != b[1];
        for parent in [cut, side].into_iter().take(if slanted { 1 } else { 2 }) {
            for boundary in regions {
                let kind = ViewKind::Detail { parent, boundary, border: false };
                details.push((parent, add(&mut d, &mut id_source, kind, ViewPlace::At([60.0, 60.0]), scaled("2:1"))));
            }
        }
        let cut_along = |d: &mut Drawing, to: CuttingLine| {
            d.keeping_children(cut, |d| -> Result<()> {
                let ViewKind::Section { line, .. } = &mut view_mut(d, cut).kind else { panic!("a section") };
                *line = to;
                Ok(())
            })
            .unwrap();
        };
        let region = |d: &Drawing, id: u64| match d.view(id).unwrap().kind {
            ViewKind::Detail { boundary, .. } => boundary,
            _ => panic!("a detail"),
        };
        let shown = |d: &Drawing| -> Vec<(Vec3, Vec2)> {
            let point = |parent: u64, id: u64| d.resolve_view(parent).unwrap().basis.to_world(middle(region(d, id)));
            details.iter().map(|(parent, id)| (point(*parent, *id), size(region(d, *id)))).collect()
        };
        let same = |a: &[(Vec3, Vec2)], b: &[(Vec3, Vec2)]| a.iter().zip(b).all(|(a, b)| (a.0 - b.0).len() < 1e-9 && (a.1 - b.1).len() < 1e-9);
        let regions_of = |d: &Drawing| details.iter().map(|(_, id)| region(d, *id)).collect::<Vec<_>>();
        let (first, saved) = (shown(&d), regions_of(&d));
        cut_along(&mut d, line(a, b).flipped().unwrap());
        assert!(same(&shown(&d), &first), "{a:?} to {b:?}: round the same model points: {:?}", shown(&d));
        assert_ne!(regions_of(&d), saved, "{a:?} to {b:?}: on the other side of their planes");
        cut_along(&mut d, line(a, b));
        assert!(same(&shown(&d), &first), "{a:?} to {b:?}: flipped back");
        let turned = line([-30.0, 0.0], [0.0, 30.0]);
        for to in [line([a[0] + 1.0, a[1] + 2.0], [b[0] + 1.0, b[1] + 2.0]), turned] {
            let before = regions_of(&d);
            cut_along(&mut d, to);
            assert_eq!(regions_of(&d), before, "{a:?} to {b:?}: a line moved or turned leaves its details' regions");
        }
    }
}

/// What is made from a section keeps its place in the model when the section is flipped (#32740), whichever
/// way its line runs: a section cut from it, of every kind of line, cuts along the same planes with its
/// arrows the same way, and so does one cut from that; an auxiliary view of it looks the same way; and a
/// detail of the section below it stays round its model point. The views stay ones the drawing takes, and
/// a second flip gives them back.
#[test]
fn a_flipped_section_keeps_the_sections_and_auxiliary_views_made_from_it() {
    let line = |kind, points: &[[f64; 2]], arrows| CuttingLine::new(kind, points.iter().map(|p| (*p).into()).collect(), arrows).unwrap();
    let children = [
        line(SectionKind::Full, &[[12.0, -20.0], [12.0, 30.0]], ArrowSide::Right),
        line(SectionKind::Full, &[[-30.0, 4.0], [30.0, 4.0]], ArrowSide::Left),
        line(SectionKind::Full, &[[-10.0, -5.0], [20.0, 9.0]], ArrowSide::Right),
        line(SectionKind::Half, &[[-20.0, 6.0], [8.0, 6.0], [8.0, 30.0]], ArrowSide::Right),
        line(SectionKind::Offset, &[[-20.0, 6.0], [5.0, 6.0], [5.0, 12.0], [30.0, 12.0]], ArrowSide::Left),
        line(SectionKind::Aligned, &[[-20.0, 6.0], [5.0, 6.0], [20.0, 25.0]], ArrowSide::Right),
    ];
    let place = || ViewPlace::At([200.0, 100.0]);
    for (a, b) in [([-30.0, 5.0], [30.0, 5.0]), ([7.0, -30.0], [7.0, 30.0]), ([-30.0, -10.0], [30.0, 25.0])] {
        for child in &children {
            let (mut d, mut id_source, front) = front();
            let first = line(SectionKind::Full, &[a, b], ArrowSide::Right);
            let mut made = |kind: ViewKind| {
                let settings = if matches!(kind, ViewKind::Detail { .. }) { scaled("2:1") } else { ViewOverrides::default() };
                add(&mut d, &mut id_source, kind, place(), settings)
            };
            let cut = made(ViewKind::Section { parent: front, line: first.clone() });
            let below = made(ViewKind::Section { parent: cut, line: child.clone() });
            let deeper = made(ViewKind::Section { parent: below, line: children[2].clone() });
            let boundary = DetailBoundary::Circle { centre: [12.0, 4.0], radius: 3.0 };
            let detail = made(ViewKind::Detail { parent: below, boundary, border: false });
            let auxiliary = [[0.6, 0.8], [1.0, 0.0]].map(|toward| made(ViewKind::Auxiliary { parent: cut, toward }));
            let looking = made(ViewKind::Looking { parent: cut, toward: [0.0, 1.0], look: [0.6, 0.8, 0.0] });
            // Points and directions in the design's frame that must not change.
            let seen = |d: &Drawing| -> Vec<Vec3> {
                let basis = |id: u64| d.resolve_view(id).unwrap().basis;
                let mut all = Vec::new();
                for id in [below, deeper] {
                    let cut = d.resolve_view(id).unwrap().cut.unwrap();
                    all.extend(cut.line.planes(&cut.parent).unwrap().iter().flat_map(|plane| [plane.origin, plane.x, plane.normal()]));
                    all.push(basis(id).normal());
                }
                all.extend(auxiliary.map(|id| basis(id).normal()));
                let ViewKind::Looking { toward, .. } = d.view(looking).unwrap().kind else { panic!("a looking view") };
                all.extend([basis(looking).normal(), basis(cut).dir_to_world(toward.into())]);
                let ViewKind::Detail { boundary: DetailBoundary::Circle { centre, .. }, .. } = d.view(detail).unwrap().kind else {
                    panic!("a round detail")
                };
                all.push(basis(below).to_world(centre.into()));
                all
            };
            let cut_along = |d: &mut Drawing, to: CuttingLine| {
                d.keeping_children(cut, |d| -> Result<()> {
                    let ViewKind::Section { line, .. } = &mut view_mut(d, cut).kind else { panic!("a section") };
                    *line = to;
                    Ok(())
                })
                .unwrap();
            };
            let same = |a: &[Vec3], b: &[Vec3]| a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (*a - *b).len() < 1e-9);
            let case = format!("{a:?} to {b:?}, {:?} {:?}", child.kind(), child.points());
            let (before, looked) = (seen(&d), d.resolve_view(cut).unwrap().basis.normal());
            cut_along(&mut d, first.flipped().unwrap());
            assert!((d.resolve_view(cut).unwrap().basis.normal() + looked).len() < 1e-9, "{case}: the section itself looks the other way");
            assert!(same(&seen(&d), &before), "{case}: flipped: {before:?} became {:?}", seen(&d));
            d.check_views().unwrap();
            cut_along(&mut d, first);
            assert!(same(&seen(&d), &before), "{case}: flipped back");
        }
    }
}

/// What is placed on a section stays on the same part of its picture when the section is flipped (#32740),
/// which mirrors the picture: every dimension reads the same number from the same side of the model, its
/// text where it was beside it, and a balloon, its tip and a frame with its leader's end go with what they point
/// at, on a view turned on its sheet too, on a detail of the section and on a section cut from it. So do
/// chain, baseline and ordinate sets, but for the signs of a level or upright ordinate set, which grow
/// rightward or up on its view as before. On a slanted cut, whose picture isn't mirrored about an axis, a
/// level dimension measures along a direction of its own. A second flip gives every place back. Lines, ends
/// and places are taken at random.
#[test]
fn a_flipped_section_keeps_its_numbers_and_what_its_leaders_end_on() {
    use crate::drawing::balloon::Balloon;
    use crate::drawing::centre_mark::CentreMark;
    use crate::drawing::dimension::{Dimension, ModelFace, ModelPoint, SetKind, TextPlace};
    use crate::drawing::gdt::{AxisPick, Controls, DatumFeature, FeatureFrame};
    use crate::drawing::line_maths::LineCoords;
    use crate::drawing::measure::{self, LinearDirection, Reading};
    use solidcraft_geom::gdt::{Characteristic, Zone, ZoneShape};
    let mut seed = 32740u64;
    let mut next = |size: f64| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((seed >> 33) as f64 / (1u64 << 31) as f64 * 2.0 - 1.0) * size
    };
    let edge = |name: &str| ModelEdge { body: "Plate".into(), origin_feature: 7, name: name.into(), path: Vec::new() };
    let face: ModelFace = serde_json::from_value(json!({"body": "Plate", "origin_feature": 7, "name": "F1:top"})).unwrap();
    let near = |a: Vec3, b: Vec3| (a - b).len() < 1e-6;
    for turn in 0..60 {
        // Level and upright cuts as well as slanted ones.
        let (a, b) = match turn % 3 {
            0 => ([-30.0, 5.0], [30.0, 5.0]),
            1 => ([7.0, -30.0], [7.0, 30.0]),
            _ => ([-30.0, next(25.0)], [30.0, next(25.0)]),
        };
        let line = CuttingLine::new(SectionKind::Full, vec![a.into(), b.into()], ArrowSide::Right).unwrap();
        let (mut d, mut id_source, front) = front();
        let cut = add(
            &mut d,
            &mut id_source,
            ViewKind::Section { parent: front, line: line.clone() },
            ViewPlace::At([320.0, 60.0]),
            ViewOverrides::default(),
        );
        let boundary = DetailBoundary::Circle { centre: [12.0, 4.0], radius: 3.0 };
        let detail =
            add(&mut d, &mut id_source, ViewKind::Detail { parent: cut, boundary, border: false }, ViewPlace::At([60.0, 60.0]), scaled("2:1"));
        let across = CuttingLine::new(SectionKind::Full, vec![[next(20.0), -20.0].into(), [next(20.0), 30.0].into()], ArrowSide::Left).unwrap();
        let below =
            add(&mut d, &mut id_source, ViewKind::Section { parent: cut, line: across }, ViewPlace::At([200.0, 60.0]), ViewOverrides::default());
        if turn % 2 == 1 {
            view_mut(&mut d, cut).rotation = kept_turn(next(180.0));
        }
        let ways = [LinearDirection::Horizontal, LinearDirection::Vertical, LinearDirection::Along(Vec2::new(next(1.0) + 1.5, next(3.0)))];
        let mut dimensions = Vec::new();
        let corner: ModelPoint = serde_json::from_value(json!({"body": "Plate", "origin_feature": 7, "edges": ["F1:top"]})).unwrap();
        for view in [cut, detail, below] {
            let basis = d.resolve_view(view).unwrap().basis;
            for (at, direction) in ways.into_iter().flat_map(|way| [0, 1, 2, 3].map(|at| (at, way))) {
                let id = d.allocate_id(&mut id_source).unwrap();
                // Its points on the view's plane, in order along its line: a baseline set's origin is
                // before its targets, an ordinate set's is among them.
                let mut points = [(); 4].map(|()| Vec2::new(next(40.0), next(40.0)));
                let along = measure::axis(direction, Vec2::X).unwrap();
                points.sort_by(|a, b| a.dot(along).total_cmp(&b.dot(along)));
                let [first, second, third, last] = points;
                let (origin, targets) = (corner.clone(), vec![corner.clone(); 3]);
                let (kind, points) = match at {
                    0 => (DimensionKind::Linear { a: origin, b: corner.clone(), direction, reading: Reading::Projected }, vec![third, first]),
                    1 => (DimensionKind::Chain { points: vec![corner.clone(); 4], direction }, points.to_vec()),
                    2 => (DimensionKind::Baseline { origin, targets, direction }, vec![first, last, second, third]),
                    _ => (DimensionKind::Ordinate { origin, targets, direction }, vec![second, last, first, third]),
                };
                d.add_dimensions([Arc::new(Dimension {
                    id,
                    view,
                    kind,
                    offset_mm: next(20.0),
                    text: TextPlace::At([next(60.0), next(60.0)]),
                    decimals: 2,
                    override_text: None,
                    tolerance: None,
                    role: Default::default(),
                    last_good: None,
                    from_model: None,
                    tolerance_from: None,
                    text_height: None,
                    text_direction: None,
                    alternate_unit: None,
                    length_format: None,
                    first_end: None,
                    second_end: None,
                    extension_from_point: false,
                })]);
                // Its model points, on the view's plane, and whether its numbers' signs are the view's.
                let signs = at == 3 && !matches!(direction, LinearDirection::Along(_));
                dimensions.push((id, signs, points.into_iter().map(|p| basis.to_world(p)).collect::<Vec<Vec3>>()));
            }
        }
        let mut place = || [next(60.0), next(60.0)];
        let arms = [1.0, 2.0, 3.0, 4.0];
        // A balloon, a datum feature on a face and an uneven centre mark on each view.
        let placed = [cut, detail, below].map(|view| {
            let [balloon, datum, mark] = [(); 3].map(|()| d.allocate_id(&mut id_source).unwrap());
            d.balloons.add([Arc::new(Balloon {
                id: balloon,
                view,
                edge: edge("F1:top|F1:left"),
                at: place(),
                parts_list: None,
                along: None,
                tip: Some(place()),
            })]);
            let controls = Controls::Face { face: face.clone(), end: place() };
            d.datum_features.add([Arc::new(DatumFeature { id: datum, view, controls, at: place(), letters: "A".into() })]);
            let end_overshoot_mm = Some(arms);
            d.add_centre_marks([Arc::new(CentreMark { id: mark, view, edge: edge("F1:hole"), overshoot_mm: 2.0, end_overshoot_mm, along: None })]);
            (view, balloon, datum, mark)
        });
        let [(_, balloon, ..), ..] = placed;
        // A position frame on each view, on a hole's axis picked by its wall (#35507).
        let on_axis = placed.map(|(view, ..)| {
            let id = d.allocate_id(&mut id_source).unwrap();
            let controls = Controls::Axis(AxisPick::Face { face: face.clone(), end: place() });
            let zone = Zone { value_mm: 0.05, shape: ZoneShape::Diameter, material: None, projected_height_mm: None };
            let characteristic = Characteristic::Position;
            let (tolerance_text, datums) = (String::new(), Vec::new());
            d.feature_frames.add([Arc::new(FeatureFrame { id, view, controls, at: place(), characteristic, zone, tolerance_text, datums })]);
            (view, id)
        });
        // What each says about the model: numbers, then places and directions in the design's frame.
        let said = |d: &Drawing| -> (Vec<f64>, Vec<Vec3>) {
            let (mut numbers, mut places) = (Vec::new(), Vec::new());
            for (id, signs, points) in &dimensions {
                let dimension = d.dimension(*id).unwrap();
                let basis = d.resolve_view(dimension.view).unwrap().basis;
                let way = dimension.kind.direction().unwrap();
                let (first, rest) = points.split_first().unwrap();
                let members = match dimension.kind {
                    DimensionKind::Chain { .. } => measure::chain(&basis, points, way).unwrap().members,
                    DimensionKind::Baseline { .. } => measure::from_origin(&basis, *first, rest, way, SetKind::Baseline).unwrap().members,
                    DimensionKind::Ordinate { .. } => measure::from_origin(&basis, *first, rest, way, SetKind::Ordinate).unwrap().members,
                    _ => vec![measure::linear(&basis, *first, rest[0], way, Reading::Projected).unwrap()],
                };
                numbers.extend(members.iter().map(|member| if *signs { member.value.abs() } else { member.value }));
                let line = LineCoords::forward(way, Vec2::X).unwrap();
                places.push(basis.dir_to_world(line.normal * dimension.offset_mm));
                let TextPlace::At(at) = dimension.text else { panic!("a placed text") };
                places.push(basis.dir_to_world(at.into()));
            }
            for (view, balloon, datum, _) in placed {
                let drawn = d.resolve_view(view).unwrap().drawn();
                let (balloon, datum) = (d.balloons.by_id(balloon).unwrap(), d.datum_features.by_id(datum).unwrap());
                let Controls::Face { end, .. } = datum.controls else { panic!("on a face") };
                places.extend([balloon.at, balloon.tip.unwrap(), datum.at, end].map(|at| drawn.dir_to_world(at.into())));
            }
            for (view, frame) in on_axis {
                let drawn = d.resolve_view(view).unwrap().drawn();
                let frame = d.feature_frames.by_id(frame).unwrap();
                let Controls::Axis(AxisPick::Face { end, .. }) = frame.controls else { panic!("on an axis") };
                places.extend([frame.at, end].map(|at| drawn.dir_to_world(at.into())));
            }
            (numbers, places)
        };
        let same = |a: &(Vec<f64>, Vec<Vec3>), b: &(Vec<f64>, Vec<Vec3>)| {
            a.0.len() == b.0.len() && a.0.iter().zip(&b.0).all(|(a, b)| (a - b).abs() < 1e-6) && a.1.iter().zip(&b.1).all(|(a, b)| near(*a, *b))
        };
        let cut_along = |d: &mut Drawing, to: CuttingLine| {
            d.keeping_children(cut, |d| -> Result<()> {
                let ViewKind::Section { line, .. } = &mut view_mut(d, cut).kind else { panic!("a section") };
                *line = to;
                Ok(())
            })
            .unwrap();
        };
        let ends_of = |d: &Drawing, mark: u64| d.centre_marks.iter().find(|one| one.id == mark).unwrap().ends();
        // A centre mark's arms, as the model directions they point along, and how far each runs.
        let arms_of = |d: &Drawing, view: u64, mark: u64| -> Vec<Vec3> {
            let drawn = d.resolve_view(view).unwrap().drawn();
            let ends = ends_of(d, mark);
            let mut arms: Vec<Vec3> =
                [Vec2::X, Vec2::Y, -Vec2::X, -Vec2::Y].into_iter().zip(ends).map(|(way, end)| drawn.dir_to_world(way * end)).collect();
            arms.sort_by(|a, b| a.len().total_cmp(&b.len()));
            arms
        };
        let pointed = placed.map(|(view, _, _, mark)| arms_of(&d, view, mark));
        let (before, tip) = (said(&d), d.balloons.by_id(balloon).unwrap().tip);
        cut_along(&mut d, line.flipped().unwrap());
        assert!(same(&said(&d), &before), "{a:?} to {b:?}: flipped: {before:?} became {:?}", said(&d));
        assert_ne!(d.balloons.by_id(balloon).unwrap().tip, tip, "{a:?} to {b:?}: the tip moved on the sheet");
        // Each arm of an uneven mark runs as far as it did, on the arm nearest to where it pointed. On a view
        // whose picture is mirrored about an axis that is where it was: not on one turned on its sheet, nor on
        // a section cut across at a slant, whose picture the flip turns.
        for ((view, _, _, mark), pointed) in placed.into_iter().zip(&pointed) {
            let now = arms_of(&d, view, mark);
            let nearest = |(a, b): (&Vec3, &Vec3)| (a.len() - b.len()).abs() < 1e-6 && a.dot(*b) > (0.5f64.sqrt() - 1e-6) * a.len() * b.len();
            assert!(now.iter().zip(pointed).all(nearest), "{a:?} to {b:?}: {pointed:?} became {now:?}");
            if turn % 3 != 2 && view != below && d.view(view).unwrap().rotation == 0.0 {
                assert!(now.iter().zip(pointed).all(|(a, b)| near(*a, *b)), "{a:?} to {b:?}: {pointed:?} became {now:?}");
            }
        }
        if turn % 3 != 2 {
            let level = d.dimension(dimensions[0].0).unwrap().kind.direction();
            assert_eq!(level, Some(LinearDirection::Horizontal), "{a:?} to {b:?}: a level dimension stays level");
        }
        cut_along(&mut d, line.clone());
        assert!(same(&said(&d), &before), "{a:?} to {b:?}: flipped back");
        for (.., mark) in placed {
            assert_eq!(ends_of(&d, mark), arms, "{a:?} to {b:?}: its arms too");
        }
        // A line only slid shows the section the same way round: nothing on it moves.
        let slid =
            CuttingLine::new(SectionKind::Full, vec![Vec2::from(a) + Vec2::new(1.0, 2.0), Vec2::from(b) + Vec2::new(1.0, 2.0)], ArrowSide::Right);
        let tip = |d: &Drawing| d.balloons.by_id(balloon).unwrap().tip;
        let kept = tip(&d);
        cut_along(&mut d, slid.unwrap());
        assert!(same(&said(&d), &before) && tip(&d) == kept, "{a:?} to {b:?}: a line slid");
    }
}

/// A base view turned from front to back shows the same picture mirrored left to right, so what is placed
/// on it goes with the picture as on a flipped section (#32741): a balloon and its tip, and the arms of an
/// uneven centre mark. Turned to the top, which shows another picture, they stay on the paper.
#[test]
fn a_front_view_turned_to_the_back_keeps_what_is_placed_on_its_picture() {
    use crate::drawing::balloon::Balloon;
    use crate::drawing::centre_mark::CentreMark;
    let (mut d, mut id_source, front) = front();
    let edge = ModelEdge { body: "Plate".into(), origin_feature: 7, name: "F1:hole".into(), path: Vec::new() };
    let [balloon, mark] = [(); 2].map(|()| d.allocate_id(&mut id_source).unwrap());
    d.balloons.add([Arc::new(Balloon {
        id: balloon,
        view: front,
        edge: edge.clone(),
        at: [30.0, -20.0],
        parts_list: None,
        along: None,
        tip: Some([5.0, 6.0]),
    })]);
    let end_overshoot_mm = Some([1.0, 2.0, 3.0, 4.0]);
    d.add_centre_marks([Arc::new(CentreMark { id: mark, view: front, edge, overshoot_mm: 2.0, end_overshoot_mm, along: None })]);
    let look = |d: &mut Drawing, to: NamedView| {
        d.keeping_children(front, |d| -> Result<()> {
            let ViewKind::Base { view, .. } = &mut view_mut(d, front).kind else { panic!("a base view") };
            *view = ViewDirection::Named(to);
            Ok(())
        })
        .unwrap();
        let balloon = d.balloons.by_id(balloon).unwrap();
        (balloon.at, balloon.tip.unwrap(), d.centre_marks.iter().find(|one| one.id == mark).unwrap().ends())
    };
    let near = |a: ([f64; 2], [f64; 2], [f64; 4]), b: ([f64; 2], [f64; 2], [f64; 4])| {
        (Vec2::from(a.0) - Vec2::from(b.0)).len() < 1e-9 && (Vec2::from(a.1) - Vec2::from(b.1)).len() < 1e-9 && a.2 == b.2
    };
    let as_placed = ([30.0, -20.0], [5.0, 6.0], [1.0, 2.0, 3.0, 4.0]);
    let back = look(&mut d, NamedView::Back);
    assert!(near(back, ([-30.0, -20.0], [-5.0, 6.0], [3.0, 2.0, 1.0, 4.0])), "{back:?}");
    let again = look(&mut d, NamedView::Front);
    assert!(near(again, as_placed), "{again:?}");
    let top = look(&mut d, NamedView::Top);
    assert!(near(top, as_placed), "{top:?}");
}

fn parallel_breaks() -> ViewBreaks {
    ViewBreaks { line_angle: -std::f64::consts::FRAC_PI_2, shortening_axis: [1.0, 0.0], bands: vec![Band { start: 40.0, end: 80.0, gap_mm: 6.0 }] }
}

#[test]
fn view_breaks_save_on_their_own_view_and_change_its_cache_identity() {
    let (mut drawing, _, [base, right, top]) = three();
    let older = drawing.to_json().unwrap();
    assert!(!older.contains("\"breaks\""));
    assert_eq!(Drawing::from_json(&older).unwrap().to_json().unwrap(), older);
    let unbroken = drawing.resolve_view(base).unwrap();
    let definition = parallel_breaks();
    view_mut(&mut drawing, base).breaks = Some(definition.clone());
    drawing.validate().unwrap();
    let resolved = drawing.resolve_view(base).unwrap();
    assert_ne!(resolved, unbroken, "editing a break invalidates the resolved-view cache");
    assert_eq!(resolved.breaks, Some(definition));
    for child in [right, top] {
        assert!(drawing.resolve_view(child).unwrap().breaks.is_none());
        assert!(drawing.view(child).unwrap().break_map(resolved.scale.value).unwrap().is_none());
    }
    let map = drawing.view(base).unwrap().break_map(resolved.scale.value).unwrap().unwrap();
    assert_eq!(map.to_paper(Vec2::new(100.0, 10.0)).unwrap(), Some(Vec2::new(36.0, 5.0)));
    assert!(map.to_paper(Vec2::new(60.0, 0.0)).unwrap().is_none());
    let written = drawing.to_json().unwrap();
    let reopened = Drawing::from_json(&written).unwrap();
    assert_eq!(reopened, drawing);
    assert_eq!(reopened.to_json().unwrap(), written);
}

#[test]
fn view_breaks_validate_their_numbers_bands_and_resolved_scale() {
    let scale = "1:2".parse().unwrap();
    let good = parallel_breaks();
    for angle in [f64::NAN, f64::INFINITY, 1_000_001.0] {
        let mut bad = good.clone();
        bad.line_angle = angle;
        assert!(bad.map(scale).is_err());
    }
    for axis in [[0.0, 0.0], [f64::NAN, 1.0], [0.0, 1.0]] {
        let mut bad = good.clone();
        bad.shortening_axis = axis;
        assert!(bad.map(scale).is_err());
    }
    for band in [
        Band { start: 40.0, end: 40.0, gap_mm: 1.0 },
        Band { start: f64::NAN, end: 80.0, gap_mm: 1.0 },
        Band { start: 40.0, end: f64::INFINITY, gap_mm: 1.0 },
        Band { start: 40.0, end: 80.0, gap_mm: 0.0 },
        Band { start: 40.0, end: 80.0, gap_mm: f64::NAN },
        Band { start: 40.0, end: 80.0, gap_mm: 20.0 },
    ] {
        let mut bad = good.clone();
        bad.bands = vec![band];
        assert!(bad.map(scale).is_err(), "{bad:?}");
    }
    let mut bad = good.clone();
    bad.bands.clear();
    assert!(bad.map(scale).is_err());
    bad = good.clone();
    bad.bands.push(Band { start: 70.0, end: 100.0, gap_mm: 1.0 });
    assert!(bad.map(scale).is_err());
    assert!(good.map("1:100".parse().unwrap()).is_err(), "a paper gap must fit at the resolved scale");
    let (mut drawing, _, base) = front();
    view_mut(&mut drawing, base).breaks = Some(good);
    view_mut(&mut drawing, base).settings.scale = Some("1:100".parse().unwrap());
    assert!(drawing.validate().is_err());
}

#[test]
fn saved_view_breaks_bound_their_typed_band_list() {
    let mut definition = parallel_breaks();
    definition.bands = (0..MAX_BREAKS).map(|index| Band { start: index as f64 * 4.0, end: index as f64 * 4.0 + 2.0, gap_mm: 0.25 }).collect();
    definition.map("1:2".parse().unwrap()).unwrap();
    let at_cap = serde_json::to_value(&definition).unwrap();
    assert_eq!(serde_json::from_value::<ViewBreaks>(at_cap).unwrap(), definition);
    definition.bands.push(Band { start: 1000.0, end: 1002.0, gap_mm: 0.25 });
    assert!(definition.map("1:2".parse().unwrap()).is_err());
    let too_many = serde_json::to_string(&definition).unwrap();
    assert!(serde_json::from_str::<ViewBreaks>(&too_many).unwrap_err().to_string().contains("at most 64"));
    let before_decode = json!({
        "line_angle": 0.0,
        "shortening_axis": [1.0, 0.0],
        "bands": vec![json!({"not_a_band": true}); MAX_BREAKS + 1],
    });
    assert!(serde_json::from_value::<ViewBreaks>(before_decode).unwrap_err().to_string().contains("at most 64"));
}

#[test]
fn broken_view_static_limits_keep_future_edits_explicit() {
    let (mut drawing, mut source, [base, right, _]) = three();
    view_mut(&mut drawing, right).breaks = Some(parallel_breaks());
    assert!(drawing.validate().unwrap_err().to_string().contains("other than a base view"));
    view_mut(&mut drawing, right).breaks = None;
    view_mut(&mut drawing, base).breaks = Some(parallel_breaks());
    // Hidden lines are cut like visible ones (#29148); shading has no break-aware picture yet.
    for style in VisualStyle::ALL {
        view_mut(&mut drawing, base).settings.visual_style = Some(style);
        if matches!(style, VisualStyle::Visible | VisualStyle::VisibleHidden) {
            drawing.validate().unwrap();
        } else {
            assert!(drawing.validate().unwrap_err().to_string().contains("shading"), "{style:?}");
        }
    }
    view_mut(&mut drawing, base).settings.visual_style = None;
    view_mut(&mut drawing, base).settings.reference_style = Some(VisualStyle::VisibleHidden);
    drawing.validate().unwrap();
    view_mut(&mut drawing, base).settings.reference_style = Some(VisualStyle::Shaded);
    assert!(drawing.validate().unwrap_err().to_string().contains("shading"));
    view_mut(&mut drawing, base).settings.reference_style = None;
    view_mut(&mut drawing, base).rotation = 90.0;
    assert!(drawing.validate().unwrap_err().to_string().contains("turned view"));
    view_mut(&mut drawing, base).rotation = 0.0;
    view_mut(&mut drawing, base).centre_marks = Some(AutoMarks::default());
    assert!(drawing.validate().unwrap_err().to_string().contains("automatic centre marks"));
    view_mut(&mut drawing, base).centre_marks = None;
    let detail = ViewKind::Detail { parent: base, boundary: DetailBoundary::Circle { centre: [0.0, 0.0], radius: 5.0 }, border: false };
    add(&mut drawing, &mut source, detail, ViewPlace::At([250.0, 50.0]), scaled("1:1"));
    assert!(drawing.validate().unwrap_err().to_string().contains("section trace or detail marker"));
}

#[test]
fn broken_views_allow_sheet_notes_but_refuse_unmapped_view_anchors() {
    use crate::drawing::note::{Anchor, Note};
    use solidcraft_geom::cell::{Content, Part};

    let (mut drawing, mut source, base) = front();
    view_mut(&mut drawing, base).breaks = Some(parallel_breaks());
    let note = drawing.allocate_id(&mut source).unwrap();
    drawing.notes.add([Arc::new(Note {
        id: note,
        anchor: Anchor::Sheet(drawing.sheets[0].id),
        at: [10.0, 10.0],
        content: Content(vec![Part::Text("Inspect before finishing".into())]),
        cap_mm: None,
        wrap_mm: None,
        align: None,
        rotation: 0.0,
        branches: Vec::new(),
        hardware: None,
        format: false,
    })]);
    drawing.validate().unwrap();
    let index = drawing.notes.index_of(note).unwrap();
    Arc::make_mut(drawing.notes.get_mut(index).unwrap()).anchor = Anchor::View(base);
    assert!(drawing.validate().unwrap_err().to_string().contains("remove its other annotations and sketches first"));
    view_mut(&mut drawing, base).breaks = None;
    drawing.validate().unwrap();
}

#[test]
fn a_keyway_hole_with_partial_rims_is_one_mark_only_when_a_bore_owns_them() {
    use crate::drawing::auto_marks::{CircularEdge, group_candidates};
    use crate::drawing::dimension::ModelEdge;
    use cad_values::Vec2;
    use std::f64::consts::TAU;

    // A hole of radius 3 at (10, 20) with a keyway 0.6 rad wide: each rim (the top at depth 0,
    // the bottom at depth -2) is one arc from 0.3 sweeping TAU - 0.6, which leaves a 0.6 rad gap, so
    // neither is a full rim. Both run round the wall face 5.
    let rim = |name: &str, depth: f64, bore: Option<usize>| CircularEdge {
        edge: ModelEdge { body: "Plate".into(), origin_feature: 1, name: name.into(), path: Vec::new() },
        index: name.as_bytes().first().copied().unwrap_or_default() as usize,
        faces: vec![5],
        center: Vec2::new(10.0, 20.0),
        radius: 3.0,
        depth,
        spans: vec![(0.3, TAU - 0.6)],
        exact: true,
        bore,
    };
    let marks = group_candidates(&[rim("a", 0.0, Some(0)), rim("b", -2.0, Some(0))]).unwrap();
    assert_eq!(marks.len(), 1, "one hole, one mark: {marks:?}");
    assert_eq!((marks[0].center, marks[0].radius), (Vec2::new(10.0, 20.0), 3.0));
    assert_eq!(marks[0].sources.len(), 2);
    // The same arcs with no bore are partial rims: no mark, as before.
    assert!(group_candidates(&[rim("a", 0.0, None), rim("b", -2.0, None)]).unwrap().is_empty());
}

#[test]
fn bolt_circles_need_three_or_more_holes_evenly_round_one_circle() {
    use crate::drawing::auto_marks::{BoltCircles, MarkCandidate, ON_NO_CIRCLE, UNEVEN, bolt_circles};
    use cad_values::{Plane, Vec2, Vec3};

    let top = Plane { origin: Vec3::new(0.0, 0.0, 0.0), x: Vec3::new(1.0, 0.0, 0.0), y: Vec3::new(0.0, 1.0, 0.0) };
    let mark = |x: f64, y: f64, radius: f64| MarkCandidate { center: Vec2::new(x, y), radius, sources: Vec::new(), exact: true };
    let circles = |marks: &[MarkCandidate]| bolt_circles(marks, &top).map(|found| found.circles).unwrap_or_default();
    // Four Ø6 holes at (+-10, 0) and (0, +-10): all on the circle of radius 10 about the origin,
    // 90 degrees apart, so diameter 20 centred on the origin, through all four marks.
    let four = [mark(10.0, 0.0, 3.0), mark(0.0, 10.0, 3.0), mark(-10.0, 0.0, 3.0), mark(0.0, -10.0, 3.0)];
    let found = circles(&four);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!((found[0].diameter - 20.0).abs() < 1e-9 && found[0].center.x.abs() < 1e-9 && found[0].center.y.abs() < 1e-9, "{found:?}");
    assert_eq!(found[0].holes, vec![0, 1, 2, 3]);
    // Three at 0, 120 and 240 degrees round (5, 5) with radius 10: neighbours are all 10*sqrt(3)
    // apart, so the circle is diameter 20 centred on (5, 5).
    let s = 10.0 * (std::f64::consts::PI * 2.0 / 3.0).det_sin();
    let c = 10.0 * (std::f64::consts::PI * 2.0 / 3.0).det_cos();
    let three = [mark(15.0, 5.0, 3.0), mark(5.0 + c, 5.0 + s, 3.0), mark(5.0 + c, 5.0 - s, 3.0)];
    let found = circles(&three);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!((found[0].diameter - 20.0).abs() < 1e-9 && (found[0].center.x - 5.0).abs() < 1e-9 && (found[0].center.y - 5.0).abs() < 1e-9, "{found:?}");
    // A row of three, two holes and a 20 x 10 rectangle (concyclic but not even: sides 20 and
    // 10) draw nothing, and say why.
    assert!(circles(&[mark(0.0, 0.0, 3.0), mark(10.0, 0.0, 3.0), mark(20.0, 0.0, 3.0)]).is_empty());
    assert!(circles(&four[..2]).is_empty());
    let rect = [mark(0.0, 0.0, 3.0), mark(20.0, 0.0, 3.0), mark(20.0, 10.0, 3.0), mark(0.0, 10.0, 3.0)];
    let found = bolt_circles(&rect, &top).unwrap_or_default();
    assert!(found.circles.is_empty(), "{found:?}");
    assert_eq!(found.absent.iter().map(|a| (a.holes, a.why)).collect::<Vec<_>>(), vec![(4, UNEVEN)]);
    // Four holes of four sizes evenly round one circle: no size has three, but all four lie on
    // the circle of diameter 20 a quarter turn apart, so it is one bolt circle through them all.
    let mixed = [mark(10.0, 0.0, 3.0), mark(0.0, 10.0, 4.0), mark(-10.0, 0.0, 5.0), mark(0.0, -10.0, 6.0)];
    let found = circles(&mixed);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].holes, vec![0, 1, 2, 3]);
    // Hostile values draw nothing and do not panic.
    let hostile = [mark(f64::NAN, 0.0, 3.0), mark(1.0, f64::INFINITY, 3.0), mark(0.0, 0.0, -3.0)];
    assert!(circles(&hostile).is_empty());
    assert_eq!(bolt_circles(&[], &top).ok(), Some(BoltCircles::default()));
    // A body of scattered holes says it has no circle.
    let scatter = [mark(0.0, 0.0, 3.0), mark(7.0, 1.0, 3.0), mark(3.0, 9.0, 3.0), mark(1.0, 4.0, 3.0)];
    let found = bolt_circles(&scatter, &top).unwrap_or_default();
    assert_eq!(found.absent.iter().map(|a| a.why).collect::<Vec<_>>(), vec![ON_NO_CIRCLE], "{found:?}");
}

#[test]
fn bolt_circles_group_holes_by_body_and_by_circle_not_by_rim_size() {
    use crate::drawing::auto_marks::{MarkCandidate, ON_NO_CIRCLE, UNEVEN, bolt_circles};
    use crate::drawing::dimension::ModelEdge;
    use cad_values::{Plane, Vec2, Vec3};

    let top = Plane { origin: Vec3::new(0.0, 0.0, 0.0), x: Vec3::new(1.0, 0.0, 0.0), y: Vec3::new(0.0, 1.0, 0.0) };
    let edge = |body: &str, name: String| ModelEdge { body: body.into(), origin_feature: 1, name, path: Vec::new() };
    let mark = |body: &str, x: f64, y: f64, radius: f64| MarkCandidate {
        center: Vec2::new(x, y),
        radius,
        sources: vec![edge(body, format!("hole {x} {y} {radius}"))],
        exact: true,
    };
    // Four Ø6 holes a quarter turn apart round the origin on a radius of 10, in `body`.
    let ring = |body: &str, radius: f64| -> Vec<MarkCandidate> {
        [(10.0, 0.0), (0.0, 10.0), (-10.0, 0.0), (0.0, -10.0)].into_iter().map(|(x, y)| mark(body, x, y, radius)).collect()
    };
    let found = |marks: &[MarkCandidate]| bolt_circles(marks, &top).unwrap_or_default();

    // Two plates bolted together, seen down the bolts: each plate's ring is the same circle,
    // drawn once through all eight marks.
    let stacked: Vec<_> = ring("Upper", 3.0).into_iter().chain(ring("Lower", 3.0)).collect();
    let got = found(&stacked);
    assert_eq!(got.circles.len(), 1, "{got:?}");
    assert_eq!(got.circles[0].holes, (0..8).collect::<Vec<_>>());
    assert!((got.circles[0].diameter - 20.0).abs() < 1e-9);
    assert_eq!(got.circles[0].sources.len(), 8);

    // A box section's pattern through both walls: one body, each hole's two walls on one centre
    // in the view. The eight marks fold to four centres, one circle through all eight marks.
    let walls: Vec<_> = ring("Box", 3.0)
        .into_iter()
        .chain(ring("Box", 3.0).into_iter().map(|mut m| {
            m.sources = vec![edge("Box", format!("far {:?}", m.center))];
            m
        }))
        .collect();
    let got = found(&walls);
    assert_eq!(got.circles.len(), 1, "{got:?}");
    assert_eq!(got.circles[0].holes, (0..8).collect::<Vec<_>>());

    // Two identical flanges side by side, 100 apart: two circles, one on each, not one
    // scattered set of eight.
    let flanges: Vec<_> = ring("Left", 3.0)
        .into_iter()
        .chain(ring("Right", 3.0).into_iter().map(|mut m| {
            m.center.x += 100.0;
            m
        }))
        .collect();
    let got = found(&flanges);
    assert_eq!(got.circles.len(), 2, "{got:?}");
    let mut centres: Vec<f64> = got.circles.iter().map(|c| c.center.x).collect();
    centres.sort_by(f64::total_cmp);
    assert!(centres[0].abs() < 1e-9 && (centres[1] - 100.0).abs() < 1e-9, "{got:?}");

    // One of four counterbored: its hole's mark (Ø6) and its counterbore's (Ø10) share a centre
    // and fold to the hole; the circle keeps all four holes.
    let mut counterbored = ring("Plate", 3.0);
    counterbored.push(mark("Plate", 10.0, 0.0, 5.0));
    let got = found(&counterbored);
    assert_eq!(got.circles.len(), 1, "{got:?}");
    assert_eq!(got.circles[0].holes, vec![0, 1, 2, 3, 4]);

    // A counterbored hole's rim alone in a ring (its Ø10 rim only, no Ø6 mark): one circle all
    // the same, proposed by all four centres together.
    let mut rim_only = ring("Plate", 3.0);
    rim_only[0].radius = 5.0;
    let got = found(&rim_only);
    assert_eq!(got.circles.len(), 1, "{got:?}");
    assert_eq!(got.circles[0].holes, vec![0, 1, 2, 3]);

    // Alternating Ø6 and Ø8 on one pitch circle, eight holes 45 degrees apart: each size is an
    // even ring of four on the same circle, and the whole ring is even too. One circle, not two
    // on top of each other, through all eight.
    let alternating: Vec<_> = (0..8)
        .map(|k| {
            let angle = f64::from(k) * std::f64::consts::FRAC_PI_4;
            mark("Plate", 20.0 * angle.det_cos(), 20.0 * angle.det_sin(), if k % 2 == 0 { 3.0 } else { 4.0 })
        })
        .collect();
    let got = found(&alternating);
    assert_eq!(got.circles.len(), 1, "{got:?}");
    assert_eq!(got.circles[0].holes, (0..8).collect::<Vec<_>>());
    assert!((got.circles[0].diameter - 40.0).abs() < 1e-9);

    // One hole 0.01 off the circle (at radius 10.01, still a quarter turn round): far beyond the
    // zone tolerance (1e-5 for a pattern 20 across), so the four do not lie on one circle. No
    // circle, and the plate says why.
    let mut off = ring("Plate", 3.0);
    off[0].center.x = 10.01;
    let got = found(&off);
    assert!(got.circles.is_empty(), "{got:?}");
    assert_eq!(got.absent.iter().map(|a| (a.holes, a.why)).collect::<Vec<_>>(), vec![(4, ON_NO_CIRCLE)]);
    // Three equal holes left on a circle with a fourth of another size off it: the three are a
    // circle a quarter turn apart twice and a half turn once, not evenly round it.
    let mut uneven = ring("Plate", 3.0);
    uneven[0].center.x = 10.01;
    uneven[0].radius = 4.0;
    let got = found(&uneven);
    assert!(got.circles.is_empty(), "{got:?}");
    assert_eq!(got.absent.iter().map(|a| a.why).collect::<Vec<_>>(), vec![UNEVEN]);
}

/// Overlay phantom strokes have no break mapping yet. Saving or loading the combined state is
/// refused, including an explicit designed-position overlay. Empty overlays keep ordinary breaks.
#[test]
fn broken_views_refuse_overlays_on_validation_and_reading() {
    let (mut drawing, _, base) = front();
    view_mut(&mut drawing, base).breaks = Some(parallel_breaks());
    drawing.validate().unwrap();
    let mut saved = file(&drawing);
    let at = drawing.view_index(base).unwrap();
    saved["views"][at]["settings"]["overlays"] = json!(["designed"]);
    let why = Drawing::from_json(&saved.to_string()).unwrap_err().to_string();
    assert!(why.contains("overlays on a broken view"), "{why}");
    view_mut(&mut drawing, base).settings.overlays = Some(Arc::from([Pose::Designed]));
    let why = drawing.validate().unwrap_err().to_string();
    assert!(why.contains("overlays on a broken view"), "{why}");
    view_mut(&mut drawing, base).settings.overlays = Some(Arc::from([]));
    drawing.validate().unwrap();
}

#[test]
fn grid_lines_run_through_the_rows_and_columns_of_full_hole_grids() {
    use crate::drawing::auto_marks::{GridLine, MarkCandidate, grid_lines};
    use crate::drawing::dimension::ModelEdge;
    use cad_values::{Plane, Vec2, Vec3};

    let top = Plane { origin: Vec3::new(0.0, 0.0, 0.0), x: Vec3::new(1.0, 0.0, 0.0), y: Vec3::new(0.0, 1.0, 0.0) };
    let edge = |body: &str, name: String| ModelEdge { body: body.into(), origin_feature: 1, name, path: Vec::new() };
    let mark = |body: &str, x: f64, y: f64, radius: f64| MarkCandidate {
        center: Vec2::new(x, y),
        radius,
        sources: vec![edge(body, format!("hole {x} {y} {radius}"))],
        exact: true,
    };
    // Six holes in `body`: rows of three 20 apart along x, two rows 12 apart.
    let grid = |body: &str, radius: f64| -> Vec<MarkCandidate> {
        [0.0, 12.0].iter().flat_map(|y| [0.0, 20.0, 40.0].map(|x| mark(body, x, *y, radius))).collect()
    };
    let sizes = |lines: &[GridLine]| {
        let mut sizes: Vec<usize> = lines.iter().map(|line| line.holes.len()).collect();
        sizes.sort_unstable();
        sizes
    };

    // Two rows of three and three columns of two, each from its first hole's centre to its last.
    let lines = grid_lines(&grid("Plate", 3.0), &top);
    assert_eq!(sizes(&lines), vec![2, 2, 2, 3, 3], "{lines:?}");
    for line in &lines {
        let span = line.ends[0].dist(line.ends[1]);
        let along = if line.holes.len() == 3 { 40.0 } else { 12.0 };
        assert!((span - along).abs() < 1e-9, "{line:?}");
        assert_eq!(line.radii, [3.0, 3.0]);
    }

    // Two plates bolted together through the same grid: each line once, through both plates' marks.
    let stacked: Vec<_> = grid("Upper", 3.0).into_iter().chain(grid("Lower", 3.0)).collect();
    assert_eq!(sizes(&grid_lines(&stacked, &top)), vec![4, 4, 4, 6, 6]);

    // A Ø20 bore among them: the seven centres make no grid, so the six of one size are read alone.
    let mut bored = grid("Plate", 3.0);
    bored.push(mark("Plate", 20.0, 6.0, 10.0));
    assert_eq!(sizes(&grid_lines(&bored, &top)), vec![2, 2, 2, 3, 3]);

    // A counterbore's Ø10 rim folds onto its Ø6 hole's centre: the grid keeps it, and the line's
    // end is drawn from the hole's radius.
    let mut counterbored = grid("Plate", 3.0);
    counterbored.push(mark("Plate", 0.0, 0.0, 5.0));
    let lines = grid_lines(&counterbored, &top);
    assert_eq!(lines.len(), 5, "{lines:?}");
    assert!(lines.iter().all(|line| line.radii == [3.0, 3.0]), "{lines:?}");
    assert_eq!(lines.iter().filter(|line| line.holes.contains(&6)).count(), 2, "a row and a column through it");

    // A place missing, a stagger, two holes, nothing and hostile values make none.
    assert!(grid_lines(&grid("Plate", 3.0)[1..], &top).is_empty());
    let stagger = [(0.0, 0.0), (20.0, 0.0), (40.0, 0.0), (10.0, 12.0), (30.0, 12.0)].map(|(x, y)| mark("Plate", x, y, 3.0));
    assert!(grid_lines(&stagger, &top).is_empty());
    assert!(grid_lines(&grid("Plate", 3.0)[..2], &top).is_empty());
    assert!(grid_lines(&[], &top).is_empty());
    let hostile = [mark("Plate", f64::NAN, 0.0, 3.0), mark("Plate", 1.0, f64::INFINITY, 3.0), mark("Plate", 0.0, 0.0, -3.0)];
    assert!(grid_lines(&hostile, &top).is_empty());
}
