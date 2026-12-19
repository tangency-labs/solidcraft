use crate::scenario::Harness;
use cad_values::Vec3;
use serde_json::json;
use solidcraft_engine::doc::{FeatureKind, PlaneRef};
use solidcraft_engine::geom::prelude::*;

/// `ui.at {"plane": …}` gives a point that a click picks that plane at, even where another
/// origin plane hides the middle of its square (seen from the front right and a little lower
/// than iso, the XZ square covers the middle of the XY one).
#[test]
fn clicking_an_origin_plane_target_sketches_on_that_plane() {
    for (yaw, pitch) in [(-0.785, 0.615), (-1.1, 0.5), (-0.45, 0.5), (2.4, 0.6), (-2.4, 0.4)] {
        for (plane, normal) in [("XY", [0.0, 0.0, 1.0]), ("XZ", [0.0, 1.0, 0.0]), ("YZ", [1.0, 0.0, 0.0])] {
            let mut h = Harness::new();
            h.app.cam.yaw = yaw;
            h.app.cam.pitch = pitch;
            h.step(&json!({"start":"sketch.create"})).unwrap();
            h.step(&json!({"click":{"plane":plane}})).unwrap();
            let state = h.app.session.world_state().unwrap();
            let n = state.sketches.first().map(|s| s.plane.normal()).unwrap_or_default();
            let along = (n.x * normal[0] + n.y * normal[1] + n.z * normal[2]).abs();
            assert!(along > 0.999, "yaw {yaw} pitch {pitch} {plane}: sketched on a plane with normal {n:?}");
        }
    }
}

/// A box at the origin: the three origin plane squares lie on or behind its faces from every
/// view (#5431).
fn box_at_origin() -> Harness {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":50,"width":50,"height":50})).unwrap();
    h.call("ui.view", json!({"view":"iso"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.settle();
    h
}

/// The plane the sketch being edited was created on (a plane flipped to face the view, as the
/// plane it was flipped from).
fn sketch_plane(h: &Harness) -> PlaneRef {
    let sketch = h.app.session.active_sketch.expect("the click creates a sketch");
    match &h.app.session.doc.feature(sketch).unwrap().kind {
        FeatureKind::Sketch { plane: PlaneRef::Flipped { base, .. }, .. } => (**base).clone(),
        FeatureKind::Sketch { plane, .. } => plane.clone(),
        other => panic!("feature {sketch} is not a sketch: {other:?}"),
    }
}

/// While Create Sketch waits for a plane, the origin planes are drawn over the bodies, so a
/// click on one the box hides picks it through the box (#5431). From this view the box hides the
/// XY and YZ squares; the XZ square lies on its front face, and a face still wins that tie (#31).
/// Each click goes where the scenarios click a plane: on its square, clear of the other squares.
#[test]
fn create_sketch_picks_an_origin_plane_through_a_body() {
    use crate::viewport::Hit;
    for (plane, hidden) in [("XY", true), ("YZ", true), ("XZ", false)] {
        let mut h = box_at_origin();
        h.step(&json!({"start":"sketch.create"})).unwrap();
        let at = h.at(&json!({ "plane": plane })).unwrap();
        let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
        let pos = egui::pos2(at[0] as f32, at[1] as f32);
        let hits = crate::viewport::pick(&h.app, &proj, pos);
        let face = hits.iter().find_map(|x| if let Hit::Face { point, .. } = x { Some(*point) } else { None });
        let on_plane = hits.iter().find_map(|x| match x {
            Hit::Plane { name, point, .. } if name == plane => Some(*point),
            _ => None,
        });
        let (Some(face), Some(on_plane)) = (face, on_plane) else { panic!("{plane}: the box and the plane are under the pointer: {hits:?}") };
        let (o, _) = proj.ray(pos);
        if hidden {
            assert!(on_plane.dist(o) > face.dist(o) + 1.0, "{plane}: the box hides the plane where it is clicked");
        }
        h.step(&json!({"click": at})).unwrap();
        h.settle();
        let picked = sketch_plane(&h);
        if hidden {
            assert_eq!(picked, PlaneRef::Origin { name: plane.into() }, "{plane}: sketched on the origin plane");
        } else {
            assert!(matches!(picked, PlaneRef::Face { .. }), "{plane}: sketched on the face the plane lies on, not {picked:?}");
        }
    }
}

/// Away from the origin plane squares, Create Sketch still takes the body's face.
#[test]
fn create_sketch_still_picks_a_face_beside_the_origin_planes() {
    let mut h = box_at_origin();
    h.step(&json!({"start":"sketch.create"})).unwrap();
    let at = h.at(&json!({"world": [45, 45, 50]})).unwrap();
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    let hits = crate::viewport::pick(&h.app, &proj, egui::pos2(at[0] as f32, at[1] as f32));
    assert!(!hits.iter().any(|x| matches!(x, crate::viewport::Hit::Plane { .. })), "no origin plane under the pointer: {hits:?}");
    h.step(&json!({"click": at})).unwrap();
    h.settle();
    let plane = sketch_plane(&h);
    assert!(matches!(plane, PlaneRef::Face { .. }), "sketched on the top face, not {plane:?}");
}

/// The crossing origin planes lie across the whole part (#31554), so the part is picked first inside
/// them and a plane on its outline, or wherever no part is under the pointer. So are the axes, which
/// run through the part: where a face hides one, the click is the face's.
#[test]
fn crossing_origin_planes_leave_the_part_to_be_picked() {
    use crate::viewport::Hit;
    let mut h = Harness::new();
    h.call("ui.prefs", json!({"hide_origin":false,"origin_plane_layout":"crossing"}));
    h.app.run("solid.box", json!({"corner":[-25,-25,-5],"length":50,"width":50,"height":10})).unwrap();
    h.call("ui.view", json!({"view":"iso"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.settle();
    let first = |h: &mut Harness, world: [f64; 3]| {
        let at = h.at(&json!({ "world": world })).unwrap();
        let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
        crate::viewport::pick(&h.app, &proj, egui::pos2(at[0] as f32, at[1] as f32))
    };
    for creating in [false, true] {
        if creating {
            h.step(&json!({"start":"sketch.create"})).unwrap();
        }
        // The upright planes stand in front of three quarters of the top face.
        for world in [[12.0, 13.0, 5.0], [-12.0, 13.0, 5.0], [-12.0, -13.0, 5.0], [12.0, -13.0, 5.0]] {
            let hits = first(&mut h, world);
            assert!(matches!(hits.first(), Some(Hit::Face { .. })), "creating a sketch {creating}, {world:?}: {hits:?}");
            assert!(hits.iter().any(|x| matches!(x, Hit::Plane { .. })), "the planes are listed after it: {hits:?}");
        }
        for plane in ["XY", "XZ", "YZ"] {
            let at = h.at(&json!({ "plane": plane })).unwrap();
            let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
            let hits = crate::viewport::pick(&h.app, &proj, egui::pos2(at[0] as f32, at[1] as f32));
            assert!(matches!(hits.first(), Some(Hit::Plane { name, .. }) if name == plane), "{plane}: {hits:?}");
        }
    }
    h.step(&json!({"key":"Escape"})).unwrap();
    // The Z axis: in the part, then above it; its negative side below. At twice the size the planes
    // reach 52.5, past the part's lowest corner on the screen, so the negative side shows under it.
    h.call("ui.prefs", json!({"origin_plane_scale":2.0}));
    let axis = |hits: &[Hit]| matches!(hits.first(), Some(Hit::Axis { name, .. }) if name == "Z");
    assert!(!axis(&first(&mut h, [0.0, 0.0, 0.0])), "the part hides it");
    for z in [40.0, -45.0] {
        let hits = first(&mut h, [0.0, 0.0, z]);
        assert!(axis(&hits), "the axis is picked where it shows, at {z}: {hits:?}");
    }
}

/// The crossing origin planes are drawn in the theme's fill at a tenth, with the parts of their
/// edges behind another plane fainter; the corner squares and construction planes keep theirs.
#[test]
fn crossing_origin_planes_are_lighter_and_their_hidden_edges_fainter() {
    let mut h = Harness::new();
    let t = solidcraft_theme::Tokens::get();
    let count = |h: &Harness, colour: [u8; 4]| {
        let s = crate::viewport::build_highlight(&h.app);
        [&s.guide_trans, &s.guide_lines]
            .into_iter()
            .flat_map(|b| b.as_chunks::<32>().0.iter())
            .filter_map(|r| s.palette.get(crate::gpu::PaletteIndex(u32::from_le_bytes(r.get(24..28)?.try_into().ok()?))))
            .filter(|c| *c == colour)
            .count()
    };
    let (fill, edge) = (t.origin_plane.to_srgba_unmultiplied(), t.origin_plane_edge.to_srgba_unmultiplied());
    let faint = t.origin_plane_edge.gamma_multiply(0.45).to_srgba_unmultiplied();
    // Two triangles a square, four edges a square.
    assert_eq!((count(&h, fill), count(&h, edge), count(&h, faint)), (18, 12, 0), "the corner squares");
    h.call("ui.prefs", json!({"origin_plane_layout":"crossing"}));
    h.call("ui.view", json!({"view":"front"}));
    h.settle();
    assert_eq!((count(&h, fill), count(&h, faint)), (0, 2), "from the front the XZ plane hides the far edge of each of the others");
    // A turned view, which keeps the highlight's palette, still finds both edge colours in it.
    h.app.cam.yaw = -0.95;
    h.app.cam.pitch = 0.5;
    assert_eq!(count(&h, fill), 0, "no plane at the corner squares' strength");
    assert!(count(&h, edge) > 12 && count(&h, faint) > 4, "edges in front and behind: {} and {}", count(&h, edge), count(&h, faint));
    // From the top the upright planes are edge-on and hide nothing of the XY plane.
    h.call("ui.view", json!({"view":"top"}));
    h.settle();
    h.app.session.visibility.hidden_origin = vec!["XZ".into(), "YZ".into()];
    assert_eq!((count(&h, edge), count(&h, faint)), (4, 0), "one plane alone");
}

/// A construction plane through a part is drawn past the part's edges at any zoom, so the body
/// cannot hide all of it; one clear of the part keeps the small square round its origin (#13318).
#[test]
fn a_midplane_shows_round_the_part_when_zoomed_in() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":60,"width":40,"height":20,"body_name":"Box"})).unwrap();
    h.app.run("construct.plane.midplane", json!({"a":{"face":[30,0,10]},"b":{"face":[30,40,10]},"name":"Mid"})).unwrap();
    h.app.run("construct.plane.offset", json!({"base":"XY","offset":50,"name":"Above"})).unwrap();
    h.call("ui.view", json!({"view":"iso"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.settle();
    for distance in [h.app.cam.distance, 25.0, 5.0] {
        h.app.cam.distance = distance;
        h.settle();
        let quads = crate::viewport::construction_quads(&h.app);
        let quad = |name: &str| quads.iter().find(|q| q.0 == name).map(|q| q.2).unwrap_or_else(|| panic!("{name} is drawn: {quads:?}"));
        let mid = quad("Mid");
        let lo = mid.iter().fold(Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY), |a, p| Vec3::new(a.x.min(p.x), a.y.min(p.y), a.z.min(p.z)));
        let hi = mid
            .iter()
            .fold(Vec3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY), |a, p| Vec3::new(a.x.max(p.x), a.y.max(p.y), a.z.max(p.z)));
        assert!(lo.x < 0.0 && hi.x > 60.0 && lo.z < 0.0 && hi.z > 20.0, "distance {distance}: the midplane reaches past the box: {mid:?}");
        let h_side = crate::selection::origin_size(h.app.cam.half_height()) * 1.2;
        let above = quad("Above");
        let side = above[0].dist(above[1]);
        assert!((side - 2.0 * h_side).abs() < 1e-6 * h_side.max(1.0), "distance {distance}: a plane clear of the box keeps its square: {above:?}");
    }
}

/// A plane offset from a face is drawn over that face, not round its origin, the plane's point
/// nearest the world origin, which is far from this box (#4345). So is a plane offset from that
/// plane, and both follow the face when the box grows. A plane clear of the box keeps its square.
#[test]
fn a_plane_offset_from_a_face_is_drawn_over_the_face() {
    let mut h = Harness::new();
    h.app.run("parameters.add", json!({"name":"len","expression":"20 mm"})).unwrap();
    h.app.run("solid.box", json!({"length":"len","width":20,"height":10,"corner":[40,30,0],"body_name":"Box"})).unwrap();
    h.app.run("construct.plane.offset", json!({"base":{"face":[50,40,10]},"offset":5,"name":"Above"})).unwrap();
    h.app.run("construct.plane.offset", json!({"base":"Above","offset":5,"name":"Higher"})).unwrap();
    h.app.run("construct.plane.offset", json!({"base":"XY","offset":50,"name":"Clear"})).unwrap();
    h.call("ui.view", json!({"view":"iso"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.settle();
    let bounds = |q: [Vec3; 4]| {
        let lo = q.iter().fold(Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY), |a, p| Vec3::new(a.x.min(p.x), a.y.min(p.y), a.z.min(p.z)));
        let hi = q
            .iter()
            .fold(Vec3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY), |a, p| Vec3::new(a.x.max(p.x), a.y.max(p.y), a.z.max(p.z)));
        (lo, hi)
    };
    let fitted = h.app.cam.distance;
    for (len, x1) in [(None, 60.0), (Some("40 mm"), 80.0)] {
        if let Some(len) = len {
            h.app.run("parameters.change", json!({"name":"len","expression":len})).unwrap();
            h.settle();
        }
        for distance in [fitted, 25.0] {
            h.app.cam.distance = distance;
            h.settle();
            let quads = crate::viewport::construction_quads(&h.app);
            let quad = |name: &str| quads.iter().find(|q| q.0 == name).map(|q| q.2).unwrap_or_else(|| panic!("{name} is drawn: {quads:?}"));
            for (name, z) in [("Above", 15.0), ("Higher", 20.0)] {
                let (lo, hi) = bounds(quad(name));
                let at = format!("{name}, box to x {x1}, distance {distance}: {lo:?} {hi:?}");
                assert!((lo.z - z).abs() < 1e-9 && (hi.z - z).abs() < 1e-9, "{at}");
                assert!(lo.x <= 40.0 && hi.x >= x1 && lo.y <= 30.0 && hi.y >= 50.0, "covers the top face: {at}");
                let (cx, cy) = (0.5 * (lo.x + hi.x), 0.5 * (lo.y + hi.y));
                assert!((cx - 0.5 * (40.0 + x1)).abs() < 1e-6 && (cy - 40.0).abs() < 1e-6, "centred on the top face: {at}");
            }
            let h_side = crate::selection::origin_size(h.app.cam.half_height()) * 1.2;
            let clear = quad("Clear");
            assert!((clear[0].dist(clear[1]) - 2.0 * h_side).abs() < 1e-6 * h_side.max(1.0), "distance {distance}: {clear:?}");
            let (lo, hi) = bounds(clear);
            assert!((0.5 * (lo.x + hi.x)).abs() < 1e-9 && (0.5 * (lo.y + hi.y)).abs() < 1e-9, "distance {distance}: round its origin: {clear:?}");
        }
    }
}

/// #24137: the origin planes and axes are sized at their own depth. A perspective view of an empty
/// design, so nothing but the origin is in the way.
fn perspective_harness() -> Harness {
    let mut h = Harness::new();
    h.call("ui.set", json!({"perspective": true}));
    h.frames(3);
    assert!(h.app.view_fov() > 0.0, "the view is drawn in perspective");
    h
}

/// The camera as `zoom_at` toward a far cursor point leaves it: the target 9900 mm behind the origin,
/// the eye 100 mm in front of it.
fn put_target_behind_the_origin(h: &mut Harness) {
    h.app.cam.distance = 10_000.0;
    h.app.cam.target = Vec3::ZERO - h.app.cam.back() * 9_900.0;
    h.settle();
}

/// How far `p` lies in front of the eye along the view axis.
fn depth_of(app: &crate::SolveApp, p: Vec3) -> f64 {
    (app.cam.eye() - p).dot(app.cam.back())
}

#[test]
fn origin_planes_keep_their_share_of_a_perspective_view_when_the_target_is_far_behind_them() {
    let mut h = perspective_harness();
    put_target_behind_the_origin(&mut h);
    assert!((depth_of(&h.app, Vec3::ZERO) - 100.0).abs() < 1e-6);
    let size = crate::viewport::origin_plane_size(&h.app);
    assert!(size.is_finite() && size > 0.0 && size < 100.0, "the squares stay a small part of their depth, not {size} of 100");
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.expect("the viewport is laid out"));
    let height = proj.rect.height();
    let planes = crate::viewport::origin_planes(&h.app);
    assert_eq!(planes.len(), 3);
    for (name, _, q) in planes {
        let on_screen: Vec<_> = q.iter().map(|c| proj.to_screen(*c).unwrap_or_else(|| panic!("{name}: a corner is in front of the eye"))).collect();
        for (a, b) in on_screen.iter().zip(on_screen.iter().cycle().skip(1)) {
            assert!(a.distance(*b) < 0.5 * height, "{name}: a side takes {} of a {height} high view", a.distance(*b));
        }
    }
}

/// With the target at the origin, or in a parallel view wherever it is, the size is the one the
/// target's half height always gave.
#[test]
fn origin_size_is_unchanged_with_the_target_at_the_origin_and_in_parallel_views() {
    let mut h = perspective_harness();
    h.app.cam.target = Vec3::ZERO;
    h.settle();
    let was = crate::selection::origin_size(h.app.cam.half_height());
    assert_eq!(crate::viewport::origin_axis_size_at(&h.app, Vec3::ZERO), was);
    assert_eq!(crate::viewport::origin_plane_size(&h.app), was * crate::prefs::origin_plane_scale(&h.app.preferences));
    h.call("ui.set", json!({"perspective": false}));
    h.frames(3);
    assert_eq!(h.app.view_fov(), 0.0);
    h.app.cam.target = Vec3::new(500.0, -300.0, 200.0);
    h.settle();
    let was = crate::selection::origin_size(h.app.cam.half_height());
    for at in [Vec3::ZERO, Vec3::new(20.0, 30.0, 40.0), h.app.cam.eye()] {
        assert_eq!(crate::viewport::origin_axis_size_at(&h.app, at), was, "{at:?}: a parallel view has one size");
    }
}

/// An origin away from the world origin takes the size of its own depth.
#[test]
fn origin_size_follows_the_depth_of_the_origin_it_is_for() {
    let mut h = perspective_harness();
    put_target_behind_the_origin(&mut h);
    let cam = h.app.cam;
    for depth in [50.0, 100.0, 4_000.0, 10_000.0] {
        let at = cam.eye() - cam.back() * depth;
        let expected = crate::selection::origin_size(cam.half_height() * depth / cam.distance);
        let got = crate::viewport::origin_axis_size_at(&h.app, at);
        assert!((got - expected).abs() < 1e-9 * expected, "depth {depth}: {got} against {expected}");
    }
    assert!(
        crate::viewport::origin_axis_size_at(&h.app, cam.eye() - cam.back() * 50.0) < crate::viewport::origin_axis_size_at(&h.app, cam.target),
        "a nearer origin is smaller, as it looks"
    );
}

/// A component's origin planes and axes are sized where the component stands, not where the design
/// Origin is.
#[test]
fn a_component_origin_is_sized_at_its_own_position_in_perspective() {
    let mut h = perspective_harness();
    let created = h.app.run("component.create", json!({"name":"Part","grounded":false})).unwrap();
    let occurrence = created["occurrence"].as_u64().unwrap();
    h.app.run("occurrence.move", json!({"occurrence":occurrence,"translate":[20,30,40],"axis":[1,0,0],"angle":"90 deg"})).unwrap();
    h.frames(3);
    h.step(&json!({"click":{"handle":format!("fold:occurrence:{occurrence}")}})).unwrap();
    h.step(&json!({"click":{"handle":format!("fold:o:{occurrence}/origin")}})).unwrap();
    h.step(&json!({"click":{"handle":format!("eye:o:{occurrence}/origin")}})).unwrap();
    put_target_behind_the_origin(&mut h);
    let at = Vec3::new(20.0, 30.0, 40.0);
    let (own, design) = (crate::viewport::origin_axis_size_at(&h.app, at), crate::viewport::origin_axis_size_at(&h.app, Vec3::ZERO));
    assert!((own - design).abs() > 1e-6 * design, "the two origins are at different depths: {own} and {design}");
    let quads = crate::viewport::construction_quads(&h.app);
    assert_eq!(quads.len(), 3);
    for (name, _, q) in quads {
        assert!(
            (q[1].dist(q[0]) - own * crate::prefs::origin_plane_scale(&h.app.preferences)).abs() < 1e-8,
            "{name} takes the size at its own origin"
        );
    }
    for (name, a, b) in crate::viewport::construction_axis_segments(&h.app) {
        assert!((b.dist(a) - own * crate::viewport::AXIS_LEN).abs() < 1e-8, "{name} takes the arm at its own origin");
    }
}

/// Picking an origin axis uses the size it is drawn at: a point on the drawn arm picks it, one past
/// the tip does not, however far the target sits behind the origin.
#[test]
fn origin_axes_are_picked_at_the_size_they_are_drawn() {
    use crate::viewport::Hit;
    let mut h = perspective_harness();
    put_target_behind_the_origin(&mut h);
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.expect("the viewport is laid out"));
    let arm = crate::viewport::origin_axis_size_at(&h.app, Vec3::ZERO) * crate::viewport::AXIS_LEN;
    let hits_at = |along: f64| {
        let p = proj.to_screen(Vec3::X * along).expect("in front of the eye");
        crate::viewport::pick(&h.app, &proj, p)
    };
    assert!(hits_at(arm * 0.9).iter().any(|x| matches!(x, Hit::Axis { name, .. } if name == "X")), "the drawn arm is picked");
    assert!(!hits_at(arm * 4.0).iter().any(|x| matches!(x, Hit::Axis { .. })), "past the tip nothing is picked");
}

/// The origin at or behind the eye has a finite, positive size: nothing vanishes, nothing explodes.
#[test]
fn origin_size_stays_finite_when_the_origin_is_at_or_behind_the_eye() {
    let mut h = perspective_harness();
    for behind in [0.0, 1e-9, 5.0, 1_000.0] {
        h.app.cam.distance = 50.0;
        // The eye `behind` past the origin, looking away from it.
        h.app.cam.target = Vec3::ZERO - h.app.cam.back() * (50.0 + behind);
        h.settle();
        let size = crate::viewport::origin_plane_size(&h.app);
        assert!(size.is_finite() && size > 0.0, "{behind}: {size}");
        assert!(
            crate::viewport::origin_planes(&h.app).iter().all(|(_, _, q)| q.iter().all(|c| c.x.is_finite() && c.y.is_finite() && c.z.is_finite()))
        );
    }
}

/// The highlight block draws the origin planes at their size: moving the target along the view
/// changes it with the distance fixed, so the cache key has to follow.
#[test]
fn the_highlight_key_follows_the_origin_size_in_perspective() {
    let mut h = perspective_harness();
    let before = crate::viewport::highlight_key(&h.app);
    let (distance, back) = (h.app.cam.distance, h.app.cam.back());
    h.app.cam.target -= back * (distance * 0.5);
    assert_ne!(crate::viewport::highlight_key(&h.app), before, "the origin is deeper: the squares change");
}

/// A construction plane 20 above XY and a construction axis beside it, seen from the top.
fn construction_geometry() -> Harness {
    let mut h = Harness::new();
    h.app.run("construct.plane.offset", json!({"base": "XY", "offset": 20, "name": "Above"})).unwrap();
    h.app.run("construct.axis.two_points", json!({"a": {"point": [-30, 15, 0]}, "b": {"point": [-30, 15, 20]}, "name": "Post"})).unwrap();
    h.app.run("construct.point.vertex", json!({"point": {"point": [30, -25, 0]}, "name": "Peg"})).unwrap();
    h.call("ui.view", json!({"view": "iso"}));
    h.app.animate_fit_all();
    h.frames(30);
    h
}

/// Double-clicking a construction plane, axis or point in the view opens its editor, as its
/// History row does; a single click only selects it, and a double-click with Shift is left to
/// the selection.
#[test]
fn double_clicking_a_construction_plane_axis_or_point_edits_it() {
    let mut h = construction_geometry();
    let editing = |h: &Harness| h.app.dialog.as_ref().and_then(|d| d.editing).map(|(id, _)| id);
    let id = |h: &Harness, name: &str| h.app.session.doc.find_feature(name).unwrap().id;
    let on_plane = json!({"world": [10, 6, 20]});
    h.step(&json!({"click": on_plane})).unwrap();
    h.frames(30);
    assert!(h.app.dialog.is_none() && h.app.pending_feature_edit.is_none());
    let above = id(&h, "Above");
    assert!(
        h.app.session.selection.iter().any(|s| matches!(s, solidcraft_engine::Sel::Plane { feature: Some(f), .. } if *f == above)),
        "a click selects the plane: {:?}",
        h.app.session.selection
    );
    h.step(&json!({"click": on_plane, "double": true, "shift": true})).unwrap();
    h.frames(8);
    assert!(h.app.dialog.is_none(), "a double-click with a modifier is left to the selection");

    h.step(&json!({"click": on_plane, "double": true})).unwrap();
    h.frames(8);
    assert_eq!(editing(&h), Some(above), "the offset plane's editor opens");
    h.step(&json!({"widget": "Cancel"})).unwrap();
    h.settle();
    h.frames(30);
    assert!(h.app.dialog.is_none());

    h.step(&json!({"click": {"world": [-30, 15, 10]}, "double": true})).unwrap();
    h.frames(8);
    assert_eq!(editing(&h), Some(id(&h, "Post")), "the axis's editor opens");
    h.step(&json!({"widget": "Cancel"})).unwrap();
    h.settle();
    h.frames(30);
    assert!(h.app.dialog.is_none());

    h.step(&json!({"click": {"world": [30, -25, 0]}, "double": true})).unwrap();
    h.frames(8);
    assert_eq!(editing(&h), Some(id(&h, "Peg")), "the point's editor opens");
}

/// The origin planes have no editor, and with a sketch open, in this view or another, a
/// double-click on a construction plane does what it did: nothing opens.
#[test]
fn double_clicking_an_origin_plane_or_in_a_sketch_opens_nothing() {
    let mut h = construction_geometry();
    h.step(&json!({"click": {"plane": "XY"}, "double": true})).unwrap();
    h.frames(8);
    assert!(h.app.dialog.is_none() && h.app.pending_feature_edit.is_none(), "an origin plane has no editor");
    h.app.run("sketch.create", json!({"plane": "YZ"})).unwrap();
    h.call("ui.view", json!({"view": "iso"}));
    h.app.animate_fit_all();
    h.frames(30);
    h.step(&json!({"click": {"world": [10, 6, 20]}, "double": true})).unwrap();
    h.frames(8);
    assert!(h.app.dialog.is_none() && h.app.pending_feature_edit.is_none(), "the sketch stays open");
    assert!(h.app.session.active_sketch.is_some());
    // The sketch open in another view: a double-click here still leaves it open.
    h.app.session.sketching_view = Some(u64::MAX);
    h.step(&json!({"click": {"world": [10, 6, 20]}, "double": true})).unwrap();
    h.frames(8);
    assert!(h.app.dialog.is_none() && h.app.pending_feature_edit.is_none(), "a sketch open in another view stays open");
    assert!(h.app.session.active_sketch.is_some());
}
