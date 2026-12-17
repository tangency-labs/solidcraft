//! The pointer on the plane of the sketch being edited (#28123): a sketch point drag asks
//! [`active_sketch_point`] at every frame, and it copies only the plane out of the shown world
//! where the closure it replaces cloned the whole solved sketch. The results are the same, bit
//! for bit.

use super::*;
use crate::scenario::Harness;
use crate::test_support::play;
use serde_json::Value;
use solidcraft_engine::doc::SolvedSketch;
use std::cell::Cell;

thread_local! {
    /// Bytes [`active_sketch_point`] copied out of the shown world on this thread.
    static COPIED: Cell<usize> = const { Cell::new(0) };
}

pub(super) fn note_copied(bytes: usize) {
    COPIED.with(|c| c.set(c.get() + bytes));
}

fn copied() -> usize {
    COPIED.with(Cell::get)
}

fn reset() {
    COPIED.with(|c| c.set(0));
}

/// The bytes a clone of `ss` copies, at least: the value and its own arrays, not what their
/// items own in turn. Points and curves are shared arrays, which a clone does not copy.
fn cloned_bytes(ss: &SolvedSketch) -> usize {
    let sk = &ss.sketch;
    std::mem::size_of_val(ss)
        + ss.name.len()
        + std::mem::size_of_val(sk.constraints.as_slice())
        + std::mem::size_of_val(sk.patterns.as_slice())
        + std::mem::size_of_val(sk.groups.as_slice())
        + std::mem::size_of_val(sk.links.as_slice())
        + std::mem::size_of_val(sk.offsets.as_slice())
        + std::mem::size_of_val(sk.wires.as_slice())
        + std::mem::size_of_val(ss.profiles.as_slice())
        + std::mem::size_of_val(ss.profiles_3d.as_slice())
}

/// The `on_plane` closure of [`show_view`] before #28123, verbatim but for its counter: it
/// cloned the whole solved sketch to read its plane.
fn on_plane_before(app: &SolveApp, proj: &Proj, p: Pos2, bytes: &mut usize) -> Option<Vec2> {
    let ss = crate::sketch_view::active_sketch(app).and_then(|sid| crate::open_meshing::shown_world(app).sketch(sid).cloned())?;
    *bytes += cloned_bytes(&ss);
    let (o, d) = proj.ray(p);
    ss.plane.intersect_ray(o, d).map(|w| ss.plane.to_local(w))
}

fn bits(q: Option<Vec2>) -> Option<(u64, u64)> {
    q.map(|q| (q.x.to_bits(), q.y.to_bits()))
}

fn run(h: &mut Harness, id: &str, p: Value) {
    if let Err(e) = h.app.run(id, p.clone()) {
        panic!("{id} {p}: {e}");
    }
}

/// A sketch being edited on `plane`, with `rectangles` rectangles side by side.
fn sketch_of(plane: Value, rectangles: usize) -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    run(&mut h, "sketch.create", json!({ "plane": plane }));
    for k in 0..rectangles {
        let (x, y) = ((k % 10) as f64 * 12.0, (k / 10) as f64 * 12.0);
        run(&mut h, "sketch.rectangle.two_point", json!({"p0": [x, y], "p1": [x + 8.0, y + 5.0]}));
    }
    h.settle();
    h
}

fn view(h: &Harness) -> (Rect, Proj) {
    let rect = h.app.viewport.rect.expect("a visible viewport");
    (rect, projection(&h.app, rect))
}

/// xorshift64: a fixed-seed sequence without a dependency.
fn next(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

fn unit(state: &mut u64) -> f32 {
    (next(state) >> 40) as f32 / (1u64 << 24) as f32
}

/// Pointers in and around `rect` from a fixed seed, then its corners, its centre and positions
/// that are not finite or far out.
fn pointers(rect: Rect, seed: u64) -> Vec<Pos2> {
    let mut state = seed;
    let wide = rect.expand2(rect.size() * 0.5);
    let mut out: Vec<Pos2> =
        (0..200).map(|_| pos2(wide.left() + unit(&mut state) * wide.width(), wide.top() + unit(&mut state) * wide.height())).collect();
    out.extend([rect.left_top(), rect.right_top(), rect.left_bottom(), rect.right_bottom(), rect.center()]);
    let c = rect.center();
    for v in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, f32::MAX, -f32::MAX, 1e30, -0.0, f32::MIN_POSITIVE] {
        out.extend([pos2(v, c.y), pos2(c.x, v), pos2(v, v)]);
    }
    out
}

#[test]
fn the_pointer_lands_on_the_sketch_plane_bit_for_bit_as_before() {
    let planes = [json!("XY"), json!("XZ"), json!("YZ"), json!({"origin": [30.0, -5.0, 10.0], "x_dir": [0.6, 0.0, 0.8], "y_dir": [0.0, 1.0, 0.0]})];
    let mut landed = 0;
    let mut missed = 0;
    for (i, plane) in planes.into_iter().enumerate() {
        for top in [false, true] {
            let mut h = sketch_of(plane.clone(), 3);
            if top {
                h.call("ui.view", json!({"view": "top"}));
                h.frames(2);
            }
            assert!(crate::sketch_view::active_sketch(&h.app).is_some(), "plane {i}: a sketch is being edited");
            let (rect, proj) = view(&h);
            for p in pointers(rect, 0x9E37_79B9_7F4A_7C15 ^ i as u64) {
                let mut before = 0;
                let old = on_plane_before(&h.app, &proj, p, &mut before);
                let new = active_sketch_point(&h.app, &proj, p);
                assert_eq!(bits(new), bits(old), "plane {i}, top view {top}, pointer {p:?}");
                if new.is_some() {
                    landed += 1;
                } else {
                    missed += 1;
                }
            }
        }
    }
    assert!(landed > 0 && missed > 0, "both outcomes compared: {landed} landed, {missed} missed");
}

#[test]
fn with_no_sketch_open_the_pointer_lands_nowhere_and_nothing_is_copied() {
    let mut h = sketch_of(json!("XY"), 1);
    run(&mut h, "sketch.finish", json!({}));
    h.settle();
    assert!(crate::sketch_view::active_sketch(&h.app).is_none());
    let (rect, proj) = view(&h);
    reset();
    let mut before = 0;
    for p in pointers(rect, 7) {
        assert_eq!(on_plane_before(&h.app, &proj, p, &mut before), None);
        assert_eq!(active_sketch_point(&h.app, &proj, p), None);
    }
    assert_eq!((before, copied()), (0, 0));
}

/// Bytes copied by `calls` pointer positions, before and after, on a sketch of `rectangles`.
fn copies(rectangles: usize, calls: usize) -> (usize, usize) {
    let h = sketch_of(json!("XY"), rectangles);
    let (rect, proj) = view(&h);
    reset();
    let mut before = 0;
    for k in 0..calls {
        let p = rect.center() + vec2(k as f32, 0.5 * k as f32);
        let old = on_plane_before(&h.app, &proj, p, &mut before);
        assert_eq!(bits(active_sketch_point(&h.app, &proj, p)), bits(old));
    }
    (before, copied())
}

#[test]
fn a_drag_frame_copies_the_plane_and_not_the_solved_sketch() {
    let calls = 100;
    let (before, after) = copies(60, calls);
    assert_eq!(after, calls * std::mem::size_of::<Plane>(), "only the plane at each call");
    assert!(before >= 10 * after, "{before} bytes copied before against {after} now");
    let (small, _) = copies(1, calls);
    assert!(before > small, "the old copy grew with the sketch: {small} then {before}");
}

fn screen(h: &mut Harness, x: f64, y: f64) -> Pos2 {
    let [sx, sy] = h.at(&json!({"sketch": [x, y]})).expect("on screen");
    pos2(sx as f32, sy as f32)
}

fn point(h: &Harness, id: &str) -> Vec2 {
    let sid = h.app.session.active_sketch.expect("sketch mode");
    let st = h.app.session.world_state().unwrap();
    let sk = &st.sketch(sid).expect("the sketch").sketch;
    sk.resolve_point(id).and_then(|i| sk.point(i)).unwrap_or_else(|| panic!("no point {id}"))
}

/// The viewport's drag goes through [`active_sketch_point`] and still takes the corner to the
/// pointer, in one undo step.
#[test]
fn a_dragged_corner_still_follows_the_pointer_on_the_plane() {
    let mut h = Harness::new();
    h.app.home.open = false;
    run(&mut h, "sketch.create", json!({"plane": "XY"}));
    run(&mut h, "sketch.rectangle.two_point", json!({"p0": [5, 5], "p1": [25, 20]}));
    h.settle();
    let undo = h.app.session.undo.len();
    let a = screen(&mut h, 5.0, 5.0);
    let b = screen(&mut h, -3.0, -6.0);
    reset();
    h.app.synthetic.push(egui::Event::PointerMoved(a));
    h.app.synthetic.push(egui::Event::PointerButton { pos: a, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() });
    h.app.synthetic.extend((1..=8).map(|k| egui::Event::PointerMoved(a + (b - a) * (k as f32 / 8.0))));
    play(&mut h);
    assert!(h.app.viewport.point_drag.is_some(), "the drag is under way");
    let plane = std::mem::size_of::<Plane>();
    assert!(copied() > 0 && copied().is_multiple_of(plane), "a plane at each call: {} bytes", copied());
    h.app.synthetic.push(egui::Event::PointerButton { pos: b, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() });
    play(&mut h);
    assert!(h.app.viewport.point_drag.is_none());
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step for the drag");
    assert!(point(&h, "l1.start").dist(Vec2::new(-3.0, -6.0)) < 0.1, "{:?}", point(&h, "l1.start"));
}

#[test]
#[ignore = "bench: prints the bytes copied before and after"]
fn bench_on_plane_copies() {
    let calls = 120;
    println!("| Scenario | Before | After | Speedup |");
    println!("|---|---|---|---|");
    for rectangles in [1, 10, 60] {
        let (before, after) = copies(rectangles, calls);
        let ratio = before as f64 / after.max(1) as f64;
        println!("| {calls} drag frames, {rectangles} rectangles (bytes copied) | {before} | {after} | {ratio:.1}x |");
    }
}
