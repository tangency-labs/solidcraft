//! The preview session the construction readers share within one pick or highlight (#28121):
//! the same points, axes and planes as when each reader made its own copy, from one copy.

use super::*;
use cad_geom::det::DetMath;
use serde_json::json;

// ---- The readers as they were before #28121: each made its own copy of the session. ----

fn old_construction_axis_segments(app: &SolveApp) -> Vec<(String, Vec3, Vec3)> {
    let mut out: Vec<_> = app
        .session
        .shown_component_origins()
        .into_iter()
        .filter_map(|(name, g)| match g {
            solidcraft_engine::doc::construct::ConstructGeom::Axis { origin, dir } => {
                Some(component_axis_segment(name, origin, dir, origin_axis_size_at(app, origin)))
            }
            _ => None,
        })
        .collect();
    let scratch = interaction_session(app);
    let axes: Vec<_> = solidcraft_engine::view::construction_axes(scratch.as_ref().unwrap_or(&app.session))
        .into_iter()
        .filter(|(_, n, _, _)| app.session.construction_visible(n))
        .collect();
    if axes.is_empty() {
        return out;
    }
    let bb = view_bounds(app);
    out.extend(axes.into_iter().map(|(_, name, o, d)| {
        let (a, b) = axis_span(app, &bb, o, d);
        (name, a, b)
    }));
    out
}

fn old_construction_points(app: &SolveApp) -> Vec<(String, Vec3)> {
    let scratch = interaction_session(app);
    solidcraft_engine::view::construction_points(scratch.as_ref().unwrap_or(&app.session))
        .into_iter()
        .filter(|(_, n, _)| app.session.construction_visible(n))
        .map(|(_, n, p)| (n, p))
        .chain(app.session.shown_component_origins().into_iter().filter_map(|(name, g)| match g {
            solidcraft_engine::doc::construct::ConstructGeom::Point(p) => Some((name, p)),
            _ => None,
        }))
        .collect()
}

fn old_construction_quads(app: &SolveApp) -> Vec<(String, Vec3, [Vec3; 4])> {
    let size = origin_size(app.cam.half_height());
    let h = size * 1.2;
    let st = crate::open_meshing::shown_world(app);
    let bodies = body_bounds(app, &st);
    let faces = plane_face_covers(app, &st);
    let scratch = interaction_session(app);
    solidcraft_engine::view::construction_planes(scratch.as_ref().unwrap_or(&app.session))
        .into_iter()
        .filter(|(_, n, _)| app.session.construction_visible(n))
        .map(|(id, name, pl)| {
            let auto = auto_plane_extent(&pl, h, &bodies, faces.get(&name));
            let [x0, y0, x1, y1] = crate::plane_resize::extent(app, id, auto);
            let q = [Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)];
            (name, pl.normal(), q.map(|p| pl.to_world(p)))
        })
        .chain(app.session.shown_component_origins().into_iter().filter_map(|(name, g)| match g {
            solidcraft_engine::doc::construct::ConstructGeom::Plane(p) => {
                let (n, q) = component_origin_quad(&name, &p, origin_plane_size_at(app, p.origin));
                Some((name, n, q))
            }
            _ => None,
        }))
        .collect()
}

// ---- Fixtures ----

/// What the three readers return, with every coordinate as its bits (NaN compares too).
#[derive(Debug, PartialEq)]
struct Readout {
    points: Vec<(String, [u64; 3])>,
    axes: Vec<(String, [u64; 3], [u64; 3])>,
    quads: Vec<(String, [u64; 3], [[u64; 3]; 4])>,
}

fn bits(v: Vec3) -> [u64; 3] {
    [v.x.to_bits(), v.y.to_bits(), v.z.to_bits()]
}

fn readout(points: Vec<(String, Vec3)>, axes: Vec<(String, Vec3, Vec3)>, quads: Vec<(String, Vec3, [Vec3; 4])>) -> Readout {
    Readout {
        points: points.into_iter().map(|(n, p)| (n, bits(p))).collect(),
        axes: axes.into_iter().map(|(n, a, b)| (n, bits(a), bits(b))).collect(),
        quads: quads.into_iter().map(|(n, normal, q)| (n, bits(normal), q.map(bits))).collect(),
    }
}

/// The readers of one shown session, without the feature ids they carry for picks.
fn shown_readout(shown: &ShownSession<'_>) -> Readout {
    readout(
        construction_points_in(shown).into_iter().map(|(n, _, p)| (n, p)).collect(),
        construction_axis_segments_in(shown).into_iter().map(|(n, _, a, b)| (n, a, b)).collect(),
        construction_quads_in(shown).into_iter().map(|(n, _, normal, q)| (n, normal, q)).collect(),
    )
}

/// Each reader with its own copy, as before.
fn old_readout(app: &SolveApp) -> Readout {
    readout(old_construction_points(app), old_construction_axis_segments(app), old_construction_quads(app))
}

/// The readers sharing one copy, as a pick or a highlight now reads them.
fn shared_readout(app: &SolveApp) -> Readout {
    let shown = ShownSession::new(app);
    shown_readout(&shown)
}

/// The session copies `f` makes through [`interaction_session`] on this thread.
fn copies(f: impl FnOnce()) -> usize {
    INTERACTION_SCRATCHES.with(|n| n.set(0));
    f();
    INTERACTION_SCRATCHES.with(std::cell::Cell::get)
}

fn settle(app: &mut SolveApp) {
    let ctx = egui::Context::default();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        crate::preview::update(app, &ctx);
        if !app.preview.busy {
            break;
        }
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

/// Components A (grounded) and B, a 20 x 20 x 10 box each with B 30 mm along X; B holds an axis,
/// a plane and a point, the root a point of its own. A joint preview between A's top and B's
/// bottom moves B, and its construction with it.
fn joint_preview() -> SolveApp {
    let mut s = solidcraft_engine_app::session();
    crate::test_support::grounded_boxes(&[("A", 0), ("B", 30)], |id, p| s.execute(id, &p).unwrap());
    let mut app = SolveApp::new(s, crate::Services::default());
    app.run("component.activate", json!({"component":"B"})).unwrap();
    app.run("construct.axis.two_points", json!({"a":{"point":[40,10,0]},"b":{"point":[40,20,0]},"name":"MovingAxis"})).unwrap();
    app.run("construct.plane.three_points", json!({"a":{"point":[40,10,0]},"b":{"point":[40,20,0]},"c":{"point":[40,10,5]},"name":"MovingPlane"}))
        .unwrap();
    app.run("construct.point.vertex", json!({"point":{"point":[40,20,10]},"name":"MovingPoint"})).unwrap();
    app.run("component.activate", json!({"component":"root"})).unwrap();
    app.run("construct.point.three_planes", json!({"a":"XY","b":"XZ","c":"YZ","name":"Pin"})).unwrap();
    app.start("joint.create");
    let mut d = app.dialog.take().unwrap();
    for p in [Vec3::new(10.0, 10.0, 10.0), Vec3::new(40.0, 10.0, 0.0)] {
        d.pick(&app.session, crate::dialogs::face_sel(&app.session, p).unwrap());
    }
    d.preview_enabled = true;
    app.dialog = Some(d);
    settle(&mut app);
    assert!(app.preview.active && !app.preview.rolled_back && app.preview.interaction.is_some(), "a joint preview is shown");
    app
}

/// A fixed-seed generator (splitmix64), in [0, 1).
struct Rng(u64);

impl Rng {
    fn unit(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        (z >> 11) as f64 / (1u64 << 53) as f64
    }

    fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.unit()
    }
}

fn random_camera(app: &mut SolveApp, rng: &mut Rng) {
    app.cam.yaw = rng.range(-std::f64::consts::PI, std::f64::consts::PI);
    app.cam.pitch = rng.range(-1.5, 1.5);
    app.cam.distance = 10f64.det_powf(rng.range(-1.0, 4.0));
    app.cam.fov = if rng.unit() < 0.3 { 0.0 } else { rng.range(0.2, 1.4) };
    app.cam.target = Vec3::new(rng.range(-100.0, 100.0), rng.range(-100.0, 100.0), rng.range(-100.0, 100.0));
}

// ---- Parity ----

#[test]
fn shared_readers_match_a_copy_per_reader_during_a_joint_preview() {
    let mut app = joint_preview();
    let mut rng = Rng(28121);
    for _ in 0..40 {
        random_camera(&mut app, &mut rng);
        let old = old_readout(&app);
        let c = &app.cam;
        assert_eq!(shared_readout(&app), old, "yaw {}, pitch {}, distance {}, fov {}", c.yaw, c.pitch, c.distance, c.fov);
    }
    // The preview really is read: B's construction stands where the joint puts it.
    let old = old_readout(&app);
    assert!(["MovingAxis", "MovingPoint", "Pin"].iter().all(|n| old.axes.iter().any(|a| a.0 == *n) || old.points.iter().any(|p| p.0 == *n)));
    assert!(old.quads.iter().any(|q| q.0 == "MovingPlane"));
}

#[test]
fn shared_readers_match_a_copy_per_reader_without_a_preview() {
    let mut app = joint_preview();
    let mut rng = Rng(0x5EED);
    // Rolled back: the app's own session, no copy.
    app.preview.rolled_back = true;
    for _ in 0..10 {
        random_camera(&mut app, &mut rng);
        assert_eq!(shared_readout(&app), old_readout(&app));
    }
    assert_eq!(copies(|| drop(shared_readout(&app))), 0);
    app.preview.rolled_back = false;
    // A preview with no joint interaction: the app's own session too.
    let interaction = app.preview.interaction.take();
    assert_eq!(shared_readout(&app), old_readout(&app));
    assert_eq!(copies(|| drop(shared_readout(&app))), 0);
    app.preview.interaction = interaction;
    // No preview at all.
    app.preview.active = false;
    assert_eq!(shared_readout(&app), old_readout(&app));
    assert_eq!(copies(|| drop(shared_readout(&app))), 0);
}

#[test]
fn shared_readers_match_on_degenerate_cameras() {
    let mut app = joint_preview();
    for distance in [0.0, -0.0, 1e-300, 1e300, f64::MAX, f64::INFINITY, f64::NEG_INFINITY, f64::NAN] {
        for fov in [0.0, 0.8, f64::NAN] {
            app.cam.distance = distance;
            app.cam.fov = fov;
            let old = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| old_readout(&app))).ok();
            let new = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| shared_readout(&app))).ok();
            assert_eq!(new, old, "distance {distance}, fov {fov}");
        }
    }
}

#[test]
fn a_shared_session_answers_every_reader_and_repeat_alike() {
    let app = joint_preview();
    let shown = ShownSession::new(&app);
    let first = shown_readout(&shown);
    let again = shown_readout(&shown);
    assert_eq!(again, first);
    assert_eq!(first, old_readout(&app));
    // The public readers keep a copy each, as before.
    assert_eq!(readout(construction_points(&app), construction_axis_segments(&app), construction_quads(&app)), first);
}

/// #35251: a joint preview moves B's plane with B, and the view draws it there, where it is after OK.
/// The preview adds no second one, in an exploded view either, and a plane hidden in the Browser
/// stays hidden.
#[test]
fn a_joint_preview_draws_a_plane_it_moves_once_and_never_while_hidden() {
    for exploded in [false, true] {
        let mut app = joint_preview();
        if exploded {
            app.run("explode.create", json!({"name": "Up", "scale": 1, "moves": [{"occurrence": "B:1", "translate": [0, 0, 30]}]})).unwrap();
            app.run("explode.show", json!({"view": "Up"})).unwrap();
            settle(&mut app);
        }
        assert!(app.preview.active && !app.preview.rolled_back && app.preview.interaction.is_some());
        assert_eq!(app.preview.planes.len(), 1, "the preview moves the plane");
        let regular = |app: &SolveApp| construction_quads(app).into_iter().filter(|q| q.0 == "MovingPlane").map(|q| q.2).collect::<Vec<_>>();
        assert_eq!((regular(&app).len(), preview_plane_quads(&app).len()), (1, 0), "drawn once, exploded {exploded}");
        if !exploded {
            // The view's own stands where the preview has it.
            app.preview.planes[0].drawn = false;
            let (own, there) = (regular(&app)[0], preview_plane_quads(&app)[0].1);
            assert!(own.iter().zip(&there).all(|(p, q)| p.dist(*q) < 1e-6), "drawn at {own:?}, previewed at {there:?}");
        }

        app.run("browser.visibility", json!({"items": ["MovingPlane"], "visible": false})).unwrap();
        settle(&mut app);
        assert!(app.preview.active && !app.preview.rolled_back);
        assert_eq!(app.preview.planes.len(), 1, "the preview still moves the plane");
        for drawn in [true, false] {
            app.preview.planes[0].drawn = drawn;
            assert_eq!((regular(&app).len(), preview_plane_quads(&app).len()), (0, 0), "hidden, exploded {exploded}");
        }
    }
}

// ---- Counts ----

#[test]
fn a_pick_and_a_highlight_copy_the_session_once() {
    let mut app = joint_preview();
    app.fit_view();
    let proj = projection(&app, Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0)));
    let before = copies(|| drop(old_readout(&app)));
    assert_eq!(before, 3, "one copy per reader before #28121");
    assert_eq!(copies(|| drop(shared_readout(&app))), 1);
    for pos in [pos2(400.0, 300.0), pos2(10.0, 10.0), pos2(790.0, 590.0)] {
        for all in [false, true] {
            let options = PickOptions { all, include_midpoints: true, ..PickOptions::default() };
            assert_eq!(copies(|| drop(pick_hits(&app, &proj, pos, options))), 1, "a pick at {pos:?}, all {all}");
        }
    }
    assert_eq!(copies(|| drop(build_highlight(&app))), 1, "a highlight");
    let after = copies(|| drop(pick_hits(&app, &proj, pos2(400.0, 300.0), PickOptions::default())));
    assert!(after * 3 <= before, "{before} copies before, {after} after");
}

#[test]
#[ignore = "bench: prints the session copies per pick and highlight"]
fn bench_interaction_session_copies() {
    let mut app = joint_preview();
    app.fit_view();
    let proj = projection(&app, Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0)));
    let rows = [
        (
            "pick, joint preview",
            copies(|| drop(old_readout(&app))),
            copies(|| drop(pick_hits(&app, &proj, pos2(400.0, 300.0), PickOptions::default()))),
        ),
        ("highlight, joint preview", copies(|| drop(old_readout(&app))), copies(|| drop(build_highlight(&app)))),
        ("60 picks, joint preview", 60 * copies(|| drop(old_readout(&app))), {
            copies(|| {
                for i in 0..60 {
                    drop(pick_hits(&app, &proj, pos2(100.0 + 10.0 * i as f32, 300.0), PickOptions::default()));
                }
            })
        }),
    ];
    println!("| Scenario | Before | After | Speedup |");
    println!("|---|---|---|---|");
    for (name, before, after) in rows {
        let speedup = if after == 0 { "n/a".to_owned() } else { format!("{:.1}x", before as f64 / after as f64) };
        println!("| {name} (session copies) | {before} | {after} | {speedup} |");
    }
}
