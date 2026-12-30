//! #2103: the live preview of an Extrude (Cut) on a sketch attached to a face of a body inside
//! a placed component occurrence must be drawn where the viewport shows the sketch, not at the
//! component's own frame. The committed result was always correct; the preview used to be built
//! from the component-local model state (`Session::preview`) while the viewport shows placed
//! occurrences, so the tool appeared offset by the placement — seen on a mirrored STEP copy,
//! and on a plain translated copy of a component. The fix routes the tool preview through
//! `Session::preview_world` (shipped in #4455); these tests pin the placement of the cut tool
//! the preview draws.

use cad_geom::det::DetMath;
use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_engine::Session;
use solidcraft_engine::doc::{FeatureKind, PlaneRef};
use solidcraft_engine::geom::prelude::*;

fn run(s: &mut Session, command: &str, params: Value) -> Value {
    s.execute(command, &params).unwrap_or_else(|e| panic!("{command} {params}: {e}"))
}

/// The ear component: a 40 × 20 × 10 block `EarBlock` (local 0..40 x, 0..20 y, 0..10 z),
/// optionally with its body mirrored in the component's own YZ plane (the mirrored body of the
/// STEP copy — a document keeps every occurrence placement rigid, so an import's mirror lives
/// in the geometry), then its occurrence moved by [10, 20, 0] and left uncaptured: the
/// occurrence transform is what the viewport draws.
fn ear(mirror: bool) -> (Session, u64, u64) {
    let mut s = solidcraft_engine_app::session();
    let created = run(&mut s, "component.create", json!({"name": "Ear", "grounded": false}));
    let (component, occurrence) = (created["component"].as_u64().unwrap(), created["occurrence"].as_u64().unwrap());
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 10, "body_name": "EarBlock"}));
    if mirror {
        run(&mut s, "solid.mirror", json!({"bodies": ["EarBlock"], "plane": "YZ"}));
    }
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "translate": [10, 20, 0]}));
    (s, component, occurrence)
}

/// A face-attached sketch on the placed block's top face at `face_point` (world), with two
/// circular cut profiles 8 mm either side of the picked point along the face plane's x axis,
/// and the Cut command the dialog would apply: One Side, 5 mm into the material.
/// Returns the command and the sketch.
fn two_circle_cut_on_face(s: &mut Session, component: u64, occurrence: u64, face_point: [f64; 3]) -> (Vec<(String, Value)>, u64) {
    run(s, "component.activate", json!({"component": component, "occurrence": occurrence}));
    let sketch = run(s, "sketch.create", json!({"plane": {"face": face_point}, "project_edges": false}))["sketch"].as_u64().unwrap();
    // The face plane's origin is the component's own, not the pick: place the circles around
    // the picked point in the plane's coordinates so both profiles sit on the face.
    let FeatureKind::Sketch { plane: PlaneRef::Face { plane, at, .. }, .. } = &s.doc.feature(sketch).unwrap().kind else {
        panic!("a sketch on a face")
    };
    let centre = plane.to_local(*at);
    for d in [-8.0, 8.0] {
        run(s, "sketch.circle.center", json!({"center": [centre.x + d, centre.y], "radius": 3}));
    }
    run(s, "sketch.finish", json!({}));
    let commands =
        vec![("solid.extrude".to_string(), json!({"sketch": sketch, "profiles": "all", "operation": "cut", "distance": 5, "direction": "negative"}))];
    (commands, sketch)
}

/// The vertices the cut preview draws in the cut colour (the faces the cut makes, opaque red in
/// `GpuScene::tris`: records of `TRI_SIZE` bytes, position first, colour index at 24..28), as
/// their world bounds.
fn tool_bounds(built: &crate::preview::Built, colors: crate::preview::Colors) -> (Vec3, Vec3) {
    let red = [colors.removed[0], colors.removed[1], colors.removed[2], 255];
    let scene = &built.scene;
    let cut: Vec<&[u8; crate::gpu::TRI_SIZE]> = scene
        .tris
        .as_chunks::<{ crate::gpu::TRI_SIZE }>()
        .0
        .iter()
        .filter(|record| scene.palette.get(crate::gpu::PaletteIndex(u32::from_le_bytes(record[24..28].try_into().unwrap()))) == Some(red))
        .collect();
    assert!(!cut.is_empty(), "the cut preview must draw the faces it cuts");
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for record in cut {
        for k in 0..3 {
            let v = f32::from_le_bytes(record[k * 4..k * 4 + 4].try_into().unwrap()) as f64;
            lo[k] = lo[k].min(v);
            hi[k] = hi[k].max(v);
        }
    }
    (Vec3::new(lo[0], lo[1], lo[2]), Vec3::new(hi[0], hi[1], hi[2]))
}

/// The tool must sit at `want` (world): its bounds centre within a tenth of a millimetre, its
/// spans within half a millimetre (an inscribed tessellation), and far from `buggy` — where a
/// preview built from the component-local state would draw it (#2103).
fn assert_tool_at(built: &crate::preview::Built, colors: crate::preview::Colors, want: [f64; 3], buggy: [f64; 3]) {
    assert_eq!(built.error, None, "the cut preview must not fail");
    let (lo, hi) = tool_bounds(built, colors);
    let mid = [(lo.x + hi.x) / 2.0, (lo.y + hi.y) / 2.0, (lo.z + hi.z) / 2.0];
    let span = [hi.x - lo.x, hi.y - lo.y, hi.z - lo.z];
    for k in 0..3 {
        assert!((mid[k] - want[k]).abs() < 0.1, "tool centre {mid:?}, want {want:?} (the local-frame bug drew it centred near {buggy:?})");
    }
    let off = ((mid[0] - buggy[0]).det_powi(2) + (mid[1] - buggy[1]).det_powi(2) + (mid[2] - buggy[2]).det_powi(2)).sqrt();
    assert!(off > 15.0, "the tool sits at the component-local place the bug drew it ({buggy:?}, off by {off})");
    let want_span = [22.0, 6.0, 5.0];
    for k in 0..3 {
        assert!((span[k] - want_span[k]).abs() < 0.5, "tool span {span:?}, want {want_span:?}");
    }
}

/// #2103: a copy of a component translated by [10, 20, 0], a sketch on its top face with two
/// circular cut profiles: the red Cut preview sits on the sketch where the viewport shows it
/// (centred at the placed face, spanning both circles, 5 mm down into the material), not at the
/// component's own frame offset by the placement.
#[test]
fn extrude_cut_preview_on_a_face_sketch_in_a_translated_component_sits_at_the_sketch() {
    let (mut s, component, occurrence) = ear(false);
    let (commands, sketch) = two_circle_cut_on_face(&mut s, component, occurrence, [30.0, 30.0, 10.0]);
    let colors = crate::preview::Colors::from_tokens(&solidcraft_theme::Tokens::dark());
    let built = crate::preview::compute(&s, &commands, colors).unwrap();
    // Placed: the local top-face centre (20, 10, 10) plus [10, 20, 0]; the tool cuts 5 mm down.
    assert_tool_at(&built, colors, [30.0, 30.0, 7.5], [20.0, 10.0, 7.5]);
    // The sketch is anchored to the face of the placed body, as in the issue.
    let FeatureKind::Sketch { plane: PlaneRef::Face { .. }, .. } = s.doc.feature(sketch).unwrap().kind else { panic!("a sketch on a face") };
}

#[test]
fn transform_face_preview_and_redefine_draw_the_placed_support() {
    let (mut s, _, _) = ear(false);
    let colors = crate::preview::Colors::from_tokens(&solidcraft_theme::Tokens::dark());
    let params = |rise| json!({"body":"EarBlock","face":[30,30,10],"translate":[0,0,rise]});
    let command = "solid.transform_face";
    let check = |s: &Session, id: &str, p: Value, height: f64| {
        let built = crate::preview::compute(s, &[(id.into(), p)], colors).unwrap();
        assert!(built.layer.is_none(), "a face edit must not move the whole body as a GPU layer");
        assert!(built.bounds.min.dist(Vec3::new(10.0, 20.0, 0.0)) < 1e-6, "{:?}", built.bounds);
        assert!(built.bounds.max.dist(Vec3::new(50.0, 40.0, height)) < 1e-6, "{:?}", built.bounds);
    };
    check(&s, command, params(2), 12.0);
    let feature = run(&mut s, command, params(2))["feature"].as_u64().unwrap();
    check(&s, "timeline.redefine", json!({"feature":feature,"command":command,"params":params(4)}), 14.0);
}

/// #2103: the shape of the STEP repro — a component whose body was mirrored, placed as a copy
/// (a document keeps occurrence placements rigid, so an import's mirror sits in the geometry).
/// The Cut preview must still sit on the sketch at its world position, not at the component's
/// own frame, and not be thrown off by the mirrored body beside it.
#[test]
fn extrude_cut_preview_on_a_face_sketch_in_a_mirrored_component_sits_at_the_sketch() {
    let (mut s, component, occurrence) = ear(true);
    let (commands, sketch) = two_circle_cut_on_face(&mut s, component, occurrence, [30.0, 30.0, 10.0]);
    let colors = crate::preview::Colors::from_tokens(&solidcraft_theme::Tokens::dark());
    let built = crate::preview::compute(&s, &commands, colors).unwrap();
    assert_tool_at(&built, colors, [30.0, 30.0, 7.5], [20.0, 10.0, 7.5]);
    let FeatureKind::Sketch { plane: PlaneRef::Face { .. }, .. } = s.doc.feature(sketch).unwrap().kind else { panic!("a sketch on a face") };
}

/// #22942: the live preview of a pattern of components shows the copies it places, as a pattern
/// of bodies does. The copies are placements, which only the placed world shows, so the preview
/// reaches them instead of showing nothing.
#[test]
fn pattern_of_components_preview_shows_the_placed_copies() {
    let mut s = solidcraft_engine_app::session();
    run(&mut s, "component.create", json!({"name": "Peg"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "PegBody"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let colors = crate::preview::Colors::from_tokens(&solidcraft_theme::Tokens::dark());
    let rect = |extra: Value| {
        let mut p = json!({"dir1": [1, 0, 0], "count1": 3, "spacing1": 20});
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        vec![("solid.pattern.rectangular".to_string(), p)]
    };
    for objects in [json!({"components": ["Peg"]}), json!({"occurrences": [[2]]})] {
        let built = crate::preview::compute(&s, &rect(objects.clone()), colors).unwrap();
        // The seed spans 0..10 in x; three copies 20 apart span 0..50.
        assert!((built.bounds.max.x - 50.0).abs() < 1e-6, "{objects}: {:?}", built.bounds);
    }
}

/// #8400: the live preview of a mirror of components shows the copy across the plane, for the
/// same part and for a new opposite-hand part, not beside the original or not at all.
#[test]
fn mirror_of_components_preview_shows_the_copy_across_the_plane() {
    let mut s = solidcraft_engine_app::session();
    run(&mut s, "component.create", json!({"name": "Peg"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0], "body_name": "PegBody"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let colors = crate::preview::Colors::from_tokens(&solidcraft_theme::Tokens::dark());
    for how in ["instance", "opposite_hand"] {
        let cmds = vec![("solid.mirror".to_string(), json!({"components": ["Peg"], "plane": "YZ", "as": how}))];
        let built = crate::preview::compute(&s, &cmds, colors).unwrap();
        // The original spans 20..30 in x; its mirror across YZ spans -30..-20.
        assert!((built.bounds.min.x + 30.0).abs() < 1e-6, "{how}: {:?}", built.bounds);
    }
}

/// #29475: a 20 × 18 × 200 mm rail in a component turned 90° about Y, so it stands upright in
/// its own frame (z 0 … 200) and lies along X in the world (x 0 … 200), as an imported part with
/// its own placement does. The component is left active, as when picking one of its faces.
fn turned_rail() -> Session {
    let mut s = solidcraft_engine_app::session();
    let created = run(&mut s, "component.create", json!({"name": "Rail", "grounded": false}));
    let (component, occurrence) = (created["component"].as_u64().unwrap(), created["occurrence"].as_u64().unwrap());
    run(&mut s, "solid.box", json!({"length": 20, "width": 18, "height": 200, "corner": [-10, -9, 0], "body_name": "Rail"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "axis": [0, 1, 0], "angle": "90 deg", "origin": [0, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": component, "occurrence": occurrence}));
    s
}

/// The world bounds of every triangle a preview draws.
fn drawn_bounds(built: &crate::preview::Built) -> (Vec3, Vec3) {
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for record in built.scene.tris.as_chunks::<{ crate::gpu::TRI_SIZE }>().0 {
        for k in 0..3 {
            let v = f64::from(f32::from_le_bytes(record[k * 4..k * 4 + 4].try_into().unwrap()));
            lo[k] = lo[k].min(v);
            hi[k] = hi[k].max(v);
        }
    }
    (Vec3::new(lo[0], lo[1], lo[2]), Vec3::new(hi[0], hi[1], hi[2]))
}

fn assert_drawn_within(built: &crate::preview::Built, lo: [f64; 3], hi: [f64; 3], what: &str) {
    let (dlo, dhi) = drawn_bounds(built);
    for (k, (got, want)) in [dlo.x, dlo.y, dlo.z].into_iter().zip(lo).chain([dhi.x, dhi.y, dhi.z].into_iter().zip(hi)).enumerate() {
        assert!(
            (got - want).abs() < 0.01,
            "{what}: drawn from {dlo:?} to {dhi:?}, want {lo:?} to {hi:?} (bound {k}); the component's own frame stands the rail at z 0 … 200"
        );
    }
}

/// #29475: once the window's check has evaluated a Join, the preview shows the joined body
/// (`compute_whole`, lit as the view lights its target). It must be drawn where the view shows
/// the rail and where Done puts it, extended 10 mm along X, not upright in the component's frame
/// (z 0 … 210) as it was. Both ways the dialog starts a Join: from the end face, and from a sketch
/// on it.
#[test]
fn joined_preview_in_a_turned_component_is_drawn_where_the_view_shows_it() {
    let colors = crate::preview::Colors::from_tokens(&solidcraft_theme::Tokens::dark());
    for from_sketch in [false, true] {
        let mut s = turned_rail();
        let extrude = if from_sketch {
            let sketch =
                run(&mut s, "sketch.create", json!({"plane": {"face": [200.0, 0.0, 0.0]}, "project_edges": true}))["sketch"].as_u64().unwrap();
            run(&mut s, "sketch.finish", json!({}));
            json!({"sketch": sketch, "profiles": "all", "operation": "join", "distance": 10})
        } else {
            json!({"face": [200.0, 0.0, 0.0], "operation": "join", "distance": 10})
        };
        let commands = vec![("solid.extrude".to_string(), extrude.clone())];
        let built = crate::preview::compute_whole(&s, &commands, colors, &["Rail".to_string()]).unwrap();
        assert_eq!(built.error, None);
        assert_drawn_within(&built, [0.0, -9.0, -10.0], [210.0, 9.0, 10.0], "the joined preview");
        // Done puts it there too.
        run(&mut s, "solid.extrude", extrude);
        let bbox = &s.execute("inspect.measure", &json!({})).unwrap()["bodies"][0]["bbox"];
        assert!((bbox["max"][0].as_f64().unwrap() - 210.0).abs() < 1e-6, "{bbox}");
    }
}

/// #29475: a fillet's preview is the whole result too (`compute` draws it with `compute_whole`):
/// a 2 mm round on a long edge of the turned rail is drawn along X, where the view shows it.
#[test]
fn whole_preview_of_a_fillet_in_a_turned_component_is_drawn_where_the_view_shows_it() {
    let colors = crate::preview::Colors::from_tokens(&solidcraft_theme::Tokens::dark());
    let s = turned_rail();
    let commands = vec![("solid.fillet".to_string(), json!({"edges": [[100.0, 9.0, 10.0]], "radius": 2}))];
    let built = crate::preview::compute(&s, &commands, colors).unwrap();
    assert_eq!(built.error, None);
    assert_drawn_within(&built, [0.0, -9.0, -10.0], [200.0, 9.0, 10.0], "the fillet preview");
}

/// Reviews of #29480: the whole preview draws world meshes, so a placed Combine's tool move,
/// given in the tool's own frame (`combine_tool_moves`), goes from the tool as the view shows it
/// to where the cut is. In the turned rail's component (90° about Y), a quarter turn about the
/// tool's own Z must take each point of the shown mesh to where the moved tool lies (the move as
/// given turns it about the world's Z, which does not commute with the placement). With the
/// rail's occurrence moved 100 mm along X and not captured, the tool is shown moved but the cut
/// is evaluated at the design's placement, so the ghost must land there, not 100 mm off.
#[test]
fn a_placed_tools_ghost_goes_from_the_tool_as_shown_to_where_the_cut_is() {
    use solidcraft_engine::doc::apply_point;
    let mut s = turned_rail();
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1, "corner": [500, 0, 0], "body_name": "Plate"}));
    let st = s.model.state();
    // a quarter turn about the rail's own z axis, and 5 mm along its own x
    let m = [[0.0, 1.0, 0.0, 0.0], [-1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [5.0, 0.0, 0.0, 1.0]];
    let own = [Vec3::new(10.0, 9.0, 200.0), Vec3::new(-10.0, -9.0, 0.0), Vec3::new(3.0, -2.0, 50.0)];
    let check = |s: &Session, what: &str| {
        let shown = s.placed_document();
        let frames = crate::preview::Frames { shown: &shown, evaluated: &s.doc, st: &st };
        let tool_shown = crate::preview::world_frame(&shown, &st, "Rail").expect("the rail is placed");
        let tool_doc = crate::preview::world_frame(&s.doc, &st, "Rail").expect("the rail is placed");
        let ghost = frames.placed_move("Plate", "Rail", m).expect("a ghost move");
        for p in own {
            let want = apply_point(&tool_doc, apply_point(&m, p));
            let got = apply_point(&ghost, apply_point(&tool_shown, p));
            assert!((got - want).len() < 1e-9, "{what}, {p:?}: moved to {got:?}, want {want:?}");
        }
    };
    check(&s, "placed");
    let occurrence = s.doc.occurrences[0].id;
    run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "capture": false, "translate": [100, 0, 0]}));
    assert!(!s.pending_moves.is_empty(), "the move is not captured");
    check(&s, "moved and not captured");
    // without occurrences the world is the model: the move is as given
    let mut plain = solidcraft_engine_app::session();
    run(&mut plain, "solid.box", json!({"length": 20, "width": 18, "height": 200, "body_name": "Rail"}));
    let st = plain.model.state();
    let frames = crate::preview::Frames { shown: &plain.doc, evaluated: &plain.doc, st: &st };
    assert_eq!(frames.placed_move("Rail", "Rail", m), Some(m));
}

/// Review of #29480: with occurrences the world state the preview draws holds the bodies placed,
/// not what a feature reports of its result, so the radius a fillet reduced to fit (and with it
/// its tapers and Delete Face's grown faces, read the same way) must come from the feature's own
/// result, as the command's reply reads it. A design whose component sits where it was made is
/// previewed whole (one moved away takes the assembly's world preview), so the rail stays in
/// place here: a fillet of radius 12 on its four long edges, 20 × 18 in section, fits at 9 at
/// most, and the preview says what it used.
#[test]
fn a_fillet_reduced_in_a_component_reports_the_radius_it_used() {
    let colors = crate::preview::Colors::from_tokens(&solidcraft_theme::Tokens::dark());
    let mut s = solidcraft_engine_app::session();
    run(&mut s, "component.create", json!({"name": "Rail", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 18, "height": 200, "corner": [-10, -9, 0], "body_name": "Rail"}));
    assert!(!s.doc.occurrences.is_empty() && !solidcraft_engine::frames::placed(&s), "the rail's occurrence is where it was made");
    let edges = json!([[10.0, 9.0, 100.0], [-10.0, 9.0, 100.0], [10.0, -9.0, 100.0], [-10.0, -9.0, 100.0]]);
    let commands = vec![("solid.fillet".to_string(), json!({"edges": edges, "radius": 12, "fit": "reduce"}))];
    let built = crate::preview::compute(&s, &commands, colors).unwrap();
    assert_eq!(built.error, None);
    let (lo, hi) = built.applied.expect("the preview reports the radius the fillet used");
    assert!(lo > 0.0 && hi <= 9.0 + 1e-9, "applied {lo} … {hi}");
}

/// A preview compares every body of the design and reads the box around them all, and makes no
/// mesh of a placed part for it: a moved copy of the part's every triangle, one for each
/// placement, which a large assembly's first preview made and kept.
#[test]
fn a_preview_makes_no_mesh_of_the_placed_parts_it_leaves_alone() {
    let mut s = solidcraft_engine_app::session();
    let pin = run(&mut s, "component.create", json!({"name": "Pin", "grounded": false}))["component"].clone();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Pin"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    for i in 1..4 {
        run(&mut s, "occurrence.copy", json!({"component": pin, "translate": [30 * i, 0, 0]}));
    }
    let world = s.world_state().unwrap();
    let placed: Vec<_> = world.bodies.iter().filter(|b| b.placed_definition().is_some() && b.cached_mesh().is_none()).collect();
    assert!(!placed.is_empty(), "the copies are drawn from the pin's own triangles");
    let colors = crate::preview::Colors::from_tokens(&solidcraft_theme::Tokens::dark());
    let commands = vec![("solid.box".to_string(), json!({"length": 5, "width": 5, "height": 5, "corner": [0, 100, 0]}))];
    let built = crate::preview::compute(&s, &commands, colors).unwrap();
    assert!(built.replaced.is_empty() && !built.scene.tris.is_empty(), "the new box alone is drawn: {:?}", built.replaced);
    assert!(built.bounds.min.dist(Vec3::ZERO) < 1e-6 && built.bounds.max.dist(Vec3::new(100.0, 105.0, 10.0)) < 1e-6, "{:?}", built.bounds);
    assert!(placed.iter().all(|b| b.cached_mesh().is_none()), "no moved copy is made");
}
