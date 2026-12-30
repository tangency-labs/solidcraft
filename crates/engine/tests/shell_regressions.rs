//! Shell regressions found by the robustness fuzzer (docs/robustness.md).
//!
//! The box-on-box designs below have a saddle corner: where the top box's left face meets the
//! lower box's back face, four planar faces meet with convex and concave edges in turn (the
//! top box overhangs the lower box's back face). A shell splits that corner into two corners
//! joined by a new edge.
//!
//! Lower box `[0, 25] × [0, 17.5] × [0, 35]`, top box `[7.5, 22.5] × [0, 17.5 + o] × [35, 42.5]`.
//! With the bottom face open, a shell of thickness `t` leaves this cavity (for `o < 17.5 − 2t`):
//!
//! - in the lower box: `[t, 25 − t] × [t, 17.5 − t] × [0, 35 − t]`
//! - in the top box, over the lower box: `[7.5 + t, 22.5 − t] × [t, 17.5 − t] × [35 − t, 42.5 − t]`
//! - in the overhang: `[7.5 + t, 22.5 − t] × [17.5 − t, 17.5 + o − t] × [35 + t, 42.5 − t]`
//!
//! The shell's volume is the solid's volume less those three boxes.
use cad_geom::det::DetMath;
use serde_json::json;
use solidcraft_engine::Session;

fn run(s: &mut Session, id: &str, p: serde_json::Value) {
    if let Err(e) = s.execute(id, &p) {
        panic!("{id} {p}: {e}");
    }
}

/// The box on a box, overhanging the lower box's back face by `o`.
fn box_on_box(o: f64) -> Session {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"height": 35.0, "length": 25.0, "width": 17.5}));
    run(&mut s, "solid.box", json!({"corner": [7.5, 0.0, 35.0], "height": 7.5, "length": 15.0, "operation": "join", "width": 17.5 + o}));
    s
}

/// The shell's volume with the bottom face open (see the module comment).
fn open_bottom_shell_volume(o: f64, t: f64) -> f64 {
    let solid = 25.0 * 17.5 * 35.0 + 15.0 * (17.5 + o) * 7.5;
    let lower = (25.0 - 2.0 * t) * (17.5 - 2.0 * t) * (35.0 - t);
    let above = (15.0 - 2.0 * t) * (17.5 - 2.0 * t) * 7.5;
    let overhang = (15.0 - 2.0 * t) * o * (7.5 - 2.0 * t);
    solid - lower - above - overhang
}

/// Seed 83 (minimised): the overhang is 2.5 mm, and the shell opens the top box's left face.
/// The shell refused the saddle corner (`a corner whose faces don't meet the same way`).
#[test]
fn shell_box_on_box_overhanging_saddle_corner() {
    let mut s = box_on_box(2.5);
    run(&mut s, "solid.shell", json!({"faces": [[7.5, 17.5, 38.75]], "thickness": 1.5}));
    sound(&s);
    // The bottom closed and the top box's left face x = 7.5 open, so the cavity in the top box
    // runs out to it: [1.5, 23.5] × [1.5, 16] × [1.5, 33.5] in the lower box,
    // [7.5, 21] × [1.5, 16] × [33.5, 41] over it and [7.5, 21] × [16, 18.5] × [36.5, 41] in the
    // overhang, out of the solid's 25 × 17.5 × 35 + 15 × 20 × 7.5.
    let want = 25.0 * 17.5 * 35.0 + 15.0 * 20.0 * 7.5 - 22.0 * 14.5 * 32.0 - 13.5 * 14.5 * 7.5 - 13.5 * 2.5 * 4.5;
    let got = volume(&s);
    assert!((got - want).abs() < 1e-6 * want, "shell volume {got}, want {want}");
}

/// The same saddle corner with the bottom open: every face round the corner moves, and the
/// volume is exact.
#[test]
fn shell_saddle_corner_volume_is_exact() {
    for t in [1.0, 1.5] {
        let mut s = box_on_box(2.5);
        run(&mut s, "solid.shell", json!({"faces": [[12.5, 8.75, 0.0]], "thickness": t}));
        sound(&s);
        let (got, want) = (volume(&s), open_bottom_shell_volume(2.5, t));
        assert!((got - want).abs() < 1e-6 * want, "thickness {t}: shell volume {got}, want {want}");
    }
}

/// An overhang (1 mm) thinner than the wall (1.5 mm): the overhang's cavity is only 1 mm deep.
/// A corner landing outside the solid, or a wall left thin, would change the volume.
#[test]
fn shell_saddle_corner_with_an_overhang_thinner_than_the_wall() {
    let mut s = box_on_box(1.0);
    run(&mut s, "solid.shell", json!({"faces": [[12.5, 8.75, 0.0]], "thickness": 1.5}));
    sound(&s);
    let (got, want) = (volume(&s), open_bottom_shell_volume(1.0, 1.5));
    assert!((got - want).abs() < 1e-6 * want, "shell volume {got}, want {want}");
}

/// #17065: a 40 × 20 × 10 box with a 3 × 10 rib along the middle of its top (y 8.5 to 11.5, its
/// whole length), shelled with the bottom open and a wall thicker than half the rib, was refused
/// ("its walls meet", status 1042). The rib stays solid and the cavity is the box less its
/// walls, `(40 - 2t) × (20 - 2t) × (10 - t)`.
#[test]
fn a_shell_thicker_than_half_a_rib_in_the_middle_of_a_face_keeps_the_rib_solid() {
    for t in [1.6, 2.0] {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": 40.0, "width": 20.0, "height": 10.0}));
        run(&mut s, "solid.box", json!({"corner": [0.0, 8.5, 10.0], "length": 40.0, "width": 3.0, "height": 10.0, "operation": "join"}));
        run(&mut s, "solid.shell", json!({"faces": [[20.0, 10.0, 0.0]], "thickness": t}));
        sound(&s);
        let want = 40.0 * 20.0 * 10.0 + 40.0 * 3.0 * 10.0 - (40.0 - 2.0 * t) * (20.0 - 2.0 * t) * (10.0 - t);
        let got = volume(&s);
        assert!((got - want).abs() < 1e-6 * want, "thickness {t}: shell volume {got}, want {want}");
    }
}

fn volume(s: &Session) -> f64 {
    s.model.state().bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).map(|m| m.volume).unwrap_or(f64::NAN)).sum()
}

fn sound(s: &Session) {
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{errors:?}");
    let st = s.model.state();
    assert_eq!(st.bodies.len(), 1, "one body");
    for b in &st.bodies {
        assert_eq!(b.body.shell_count(), 1, "one shell");
        assert!(b.body.validity().is_empty(), "{:?}", b.body.validity());
    }
}

/// #18091: a loft from a 100 × 50 rectangle with 5 mm rounded corners on XY up to a 120 × 70 one
/// 100 mm above, guided by two rails through (±50, 0), (±40, 60) and (±60, 100) in XZ, shelled
/// 2 mm with its top open, was refused ("Bad CurveCusp"). It shells into one closed sound body:
/// the loft's nine faces left, each offset inward, and the rim between them (19 faces). The
/// walls hold at most 2 mm times the outside they line, and the curved, narrowing inner walls
/// a little less.
#[test]
fn a_shell_of_a_railed_loft_between_rounded_rectangles_builds() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Bottom"}));
    run(&mut s, "sketch.rectangle.rounded", json!({"p0": [-50, -25], "p1": [50, 25], "radius": 5}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 100, "name": "Top"}));
    run(&mut s, "sketch.rectangle.rounded", json!({"p0": [-60, -35], "p1": [60, 35], "radius": 5}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Rails"}));
    run(&mut s, "sketch.spline.fit_point", json!({"points": [[50, 0], [40, 60], [60, 100]]}));
    run(&mut s, "sketch.spline.fit_point", json!({"points": [[-50, 0], [-40, 60], [-60, 100]]}));
    run(&mut s, "sketch.finish", json!({}));
    let rails = json!([{"sketch": "Rails", "curves": ["s1"]}, {"sketch": "Rails", "curves": ["s2"]}]);
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": "Bottom"}, {"sketch": "Top"}], "rails": rails, "body_name": "Body1"}));
    let solid = volume(&s);
    let (outside, top) = {
        let st = s.model.state();
        let b = &st.bodies[0].body;
        // the open top: 120 × 70 less its corners' (4 - pi) 5²
        (solidcraft_kernel::measure(b).unwrap().area, 120.0 * 70.0 - (4.0 - std::f64::consts::PI) * 25.0)
    };
    run(&mut s, "solid.shell", json!({"body": "Body1", "faces": [[10, 9, 100]], "tangent_chain": true, "thickness": "2 mm"}));
    sound(&s);
    let m = s.execute("inspect.measure", &json!({})).unwrap();
    assert_eq!(m["bodies"][0]["faces"], json!(19), "{m}");
    let (got, most) = (volume(&s), 2.0 * (outside - top));
    assert!(got < solid && got < most && got > 0.9 * most, "shell volume {got}: at most {most}, the loft {solid}");
}

/// A shell that opens no face (rig shell/4009): a closed hollow body, the void sealed inside. A
/// 40 × 30 × 12.5 box with a 2.5 wall inside leaves a 35 × 25 × 7.5 void; grown 2.5 outside, the
/// walls are a 45 × 35 × 17.5 box less the original.
#[test]
fn a_shell_that_opens_no_face_seals_its_void() {
    for (direction, want, shells) in [("inside", 15000.0 - 35.0 * 25.0 * 7.5, 2), ("outside", 45.0 * 35.0 * 17.5 - 15000.0, 2)] {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": 40.0, "width": 30.0, "height": 12.5}));
        run(&mut s, "solid.shell", json!({"faces": [], "thickness": 2.5, "direction": direction}));
        let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
        assert!(errors.is_empty(), "{direction}: {errors:?}");
        let st = s.model.state();
        assert_eq!(st.bodies.len(), 1, "{direction}: one body");
        assert_eq!(st.bodies[0].body.shell_count(), shells, "{direction}: an outer and an inner shell");
        let got = volume(&s);
        assert!((got - want).abs() < 1e-6 * want, "{direction}: volume {got}, want {want}");
    }
}

/// #29727: a cone from R2 down to R1, 3 mm tall, with a variable round (0.14 to 0.28 mm) on its
/// top rim, shelled 0.12 mm with no face opened. The shell came back as the solid it started from
/// (21.96 mm³) with no error, and was then refused. It builds: two shells, and a volume between
/// the walls of the same cone with a constant round of 0.28 mm (4.98976 mm³) and of 0.14 mm
/// (5.01042 mm³). Each is the rounded cone less its hollow, a cone 0.12 mm in from every face with
/// a round 0.12 mm smaller, the corner a round cuts off turned about the axis at its centroid.
#[test]
fn a_closed_shell_of_a_cone_with_a_variable_rim_round_is_hollow() {
    let mut s = crate::session();
    run(&mut s, "solid.cone", json!({"radius": 2, "top_radius": 1, "height": 3, "base": [0, 0, 0], "body_name": "Part"}));
    run(
        &mut s,
        "solid.fillet",
        json!({"edges": [[0, -1, 3]], "radius": 0.14, "type": "variable", "radius2": 0.14, "start": [1, 0, 3], "mid": [[0.5, 0.28]]}),
    );
    run(&mut s, "solid.shell", json!({"faces": [], "thickness": 0.12, "body": "Part"}));
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{errors:?}");
    let body = &s.model.state().bodies[0].body;
    assert_eq!(body.shell_count(), 2, "an outer and an inner shell");
    assert!(body.validity().is_empty(), "{:?}", body.validity());
    let got = volume(&s);
    assert!(4.98976 < got && got < 5.01042, "{got}");
}

/// #43048: a taller cone with a variable round on its top rim, 0.6626 mm at the start and 0.3932
/// opposite, shelled 0.2456 mm with no face opened and with its bottom opened. 0.75.0 built both;
/// then they were refused. The volume is between the walls of the same cone with a constant round
/// of 0.6626 mm and of 0.3932 mm, worked out as in the test above.
#[test]
fn a_shell_of_a_tall_cone_with_a_variable_rim_round_builds() {
    let open_bottom = json!([[0, 0, 0]]);
    for (faces, shells, low, high) in [(json!([]), 2, 443.88647, 444.48600), (open_bottom, 1, 382.28123, 382.88075)] {
        let mut s = crate::session();
        run(&mut s, "solid.cone", json!({"radius": 9.1995, "top_radius": 4.5546, "height": 35.1077, "base": [0, 0, 0], "body_name": "Part"}));
        run(
            &mut s,
            "solid.fillet",
            json!({"edges": [[0, -4.5546, 35.1077]], "radius": 0.6626, "type": "variable", "radius2": 0.6626, "start": [4.5546, 0, 35.1077], "mid": [[0.5, 0.3932]]}),
        );
        run(&mut s, "solid.shell", json!({"faces": faces, "thickness": 0.2456, "body": "Part"}));
        let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
        assert!(errors.is_empty(), "{errors:?}");
        let body = &s.model.state().bodies[0].body;
        assert_eq!(body.shell_count(), shells);
        assert!(body.validity().is_empty(), "{:?}", body.validity());
        let got = volume(&s);
        assert!(low < got && got < high, "{got}");
    }
}

/// #17158: a box with a round pocket cut into its top through two of its sides, and the two
/// edges where the pocket's wall meets those sides rounded, so each round is tangent to the
/// pocket's wall. An outside shell moves the round and the wall out together: they stay
/// tangent along a line and meet the pocket's floor there. The shell was refused (`how far its
/// neighbours extend to meet it has no certified bound`); it builds one closed sound body.
#[test]
fn an_outside_shell_of_a_round_tangent_to_a_pocket_wall_builds() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 10}));
    run(&mut s, "sketch.circle.center", json!({"center": [35, 5], "radius": 10}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 4, "direction": "negative", "operation": "cut"}));
    // where the pocket's wall (radius 10 about (35, 5)) leaves the sides x = 40 and y = 0
    run(&mut s, "solid.fillet", json!({"edges": [[40.0, 13.660254037844387, 8.0], [26.339745962155614, 0.0, 8.0]], "radius": 2}));
    run(&mut s, "solid.shell", json!({"faces": [[10, 10, 0]], "thickness": 1.5, "direction": "outside"}));
    sound(&s);
}

/// A 40 × 30 × 10 plate with a 3 mm hole, through or 6 deep, grown an
/// outside shell of 2 with no face open: the wall fills the hole, so the shell is the 44 × 34 × 14
/// block less the plate. The through hole's was refused; the blind hole came back with no wall in
/// it, open to the outside, and no warning.
#[test]
fn an_outside_shell_thicker_than_a_holes_radius_fills_the_hole() {
    for depth in [10.0, 6.0] {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10}));
        run(&mut s, "solid.cylinder", json!({"base": [10, 10, 10.0 - depth], "radius": 1.5, "height": depth, "operation": "cut"}));
        let want = 44.0 * 34.0 * 14.0 - volume(&s);
        run(&mut s, "solid.shell", json!({"faces": [], "thickness": 2, "direction": "outside"}));
        let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
        assert!(errors.is_empty(), "{depth} deep: {errors:?}");
        let st = s.model.state();
        assert_eq!(st.bodies.len(), 1, "{depth} deep: one body");
        assert_eq!(st.bodies[0].body.shell_count(), 2, "{depth} deep: an outer and an inner shell");
        assert!(st.bodies[0].body.validity().is_empty(), "{depth} deep: {:?}", st.bodies[0].body.validity());
        let got = volume(&s);
        assert!((got - want).abs() < 1e-6 * want, "{depth} deep: volume {got}, want {want}");
    }
}

/// #15640: a cup turned about a vertical axis: a flat base (radius 26.5 at z 6.5), a short
/// upright wall, a 45° flare out to a 12.5 radius bulge, and a cone in to a flat top (radius 26.5
/// at z 83). Shelling it 2 mm inward with the top open was refused, "not supported yet: SMLib
/// shell for this geometry". It builds one closed sound body. The wall is about 2 mm everywhere,
/// so its volume is close to 2 × the area left closed (the solid's area less the top's
/// π · 26.5²): a little less, since the surface is convex but for the base's step.
#[test]
fn an_inward_shell_of_a_turned_cup_open_at_its_top_builds() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "CupProfile"}));
    // XZ's second axis points down: v = -z. The axis is the line x = -55.
    let (flare_top, bulge_bottom) = ([-96.33883476483184, -23.08916523516816], [-99.18784819126171, -36.36017831974531]);
    run(&mut s, "sketch.line", json!({"points": [flare_top, [-81.5, -8.25], [-81.5, -6.5], [-55, -6.5], [-55, -83], [-81.5, -83], bulge_bottom]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [-87.5, -31.928], "start": flare_top, "end": bulge_bottom}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.revolve",
        json!({"sketch": "CupProfile", "axis": {"origin": [-55, 0, 0], "dir": [0, 0, 1]}, "angle": "360 deg", "body_name": "Cup"}),
    );
    sound(&s);
    let area = solidcraft_kernel::measure(&s.model.state().bodies[0].body).unwrap().area;
    let closed = area - std::f64::consts::PI * 26.5 * 26.5;
    run(
        &mut s,
        "solid.shell",
        json!({"body": "Cup", "faces": [[-47.87092139840698, -7.380682529403202, 83.0]], "tangent_chain": true, "thickness": "2 mm"}),
    );
    sound(&s);
    let shelled = volume(&s);
    assert!(shelled > 0.9 * 2.0 * closed && shelled < 2.0 * closed, "{shelled} vs 2 × {closed}");
}

/// #17210: a disc with two circles swept down slanting lines onto it from either side, both
/// ending on one circle on the disc's top (oblique cylinders, mirror images, tangent to each
/// other where their crossing curve meets the disc). Shelled with the bottom open, the two
/// walls' offsets meet on that circle's offset and on a curve through it, which crosses the
/// offset top below the circle: the edge between the walls runs past the tangent point to
/// its vertex there. The shell left a gap (`a gap in its offset's loops cannot be bridged`).
/// The join itself is the kernel's `intersection_pieces_through_a_tangent_point_are_one_curve`.
#[test]
fn a_shell_of_two_sweeps_from_one_circle_meets_past_their_tangent_point() {
    let mut s = crate::session();
    let feature = |s: &mut Session, f: serde_json::Value| run(s, "timeline.add", json!({ "feature": f }));
    feature(
        &mut s,
        json!({"id": 1, "name": "Sketch1", "type": "sketch", "plane": {"type": "origin", "name": "XY"}, "sketch": {
        "points": [{"id": "origin", "pos": [0.0, 0.0], "fixed": true}, {"id": "c1.center", "pos": [0.0, 0.0], "fixed": false}],
        "curves": [{"id": "c1", "type": "circle", "c": 1, "r": 30.0, "construction": false}], "constraints": [], "counters": {"c": 1}}}),
    );
    feature(
        &mut s,
        json!({"id": 2, "name": "Extrude1", "type": "extrude", "sketch": 1, "body_names": ["Body1"], "operation": "new_body",
        "profiles": {"type": "curves", "loops": [["c1"]]}, "extent": {"distance": "8", "convention": "total_distance", "direction": "positive"}}),
    );
    feature(
        &mut s,
        json!({"id": 3, "name": "Sketch2", "type": "sketch", "plane": {"type": "flipped", "base": {"type": "origin", "name": "XZ"}}, "sketch": {
        "points": [{"id": "origin", "pos": [0.0, 0.0], "fixed": true}, {"id": "l1.start", "pos": [0.0, 8.0], "fixed": false},
            {"id": "l1.end", "pos": [40.0, 40.0], "fixed": false}, {"id": "l2.end", "pos": [-40.0, 40.0], "fixed": false}],
        "curves": [{"id": "l1", "type": "line", "a": 1, "b": 2, "construction": false}, {"id": "l2", "type": "line", "a": 1, "b": 3, "construction": false}],
        "constraints": [], "counters": {"l": 2}}}),
    );
    feature(
        &mut s,
        json!({"id": 4, "name": "Plane1", "type": "construction_plane", "plane": {"type": "through_point", "base": {"type": "origin", "name": "XY"},
        "point": {"type": "sketch_point", "sketch": 3, "point": "l1.end"}}}),
    );
    feature(
        &mut s,
        json!({"id": 5, "name": "Sketch3", "type": "sketch", "plane": {"type": "construction", "feature": 4}, "sketch": {
        "points": [{"id": "origin", "pos": [0.0, 0.0], "fixed": true}, {"id": "c1.center", "pos": [40.0, 0.0], "fixed": false}, {"id": "c2.center", "pos": [-40.0, 0.0], "fixed": false}],
        "curves": [{"id": "c1", "type": "circle", "c": 1, "r": 20.0, "construction": false}, {"id": "c2", "type": "circle", "c": 2, "r": 20.0, "construction": false}],
        "constraints": [], "counters": {"c": 2}}}),
    );
    feature(
        &mut s,
        json!({"id": 6, "name": "Sweep1", "type": "sweep", "sketch": 5, "profiles": {"type": "curves", "loops": [["c2"]]}, "path_sketch": 3, "path": ["l2"], "operation": "join"}),
    );
    feature(
        &mut s,
        json!({"id": 7, "name": "Sweep2", "type": "sweep", "sketch": 5, "profiles": {"type": "curves", "loops": [["c1"]]}, "path_sketch": 3, "path": ["l1"], "operation": "join"}),
    );
    run(&mut s, "solid.shell", json!({"body": "Body1", "faces": [[10.0, -10.0, 0.0]], "thickness": "1.5 mm", "tangent_chain": true}));
    sound(&s);
}

/// A box with a curved tunnel lofted through it (from a circle on its side, through a tilted
/// circle, to a circle on its bottom), shelled 2 mm with its top open. The shell builds but
/// SMLib's check refuses it ("Face Near missing Seam": an edge close to the seam of the tunnel's
/// wall) ([T-202](https://tickets.solidcraft.io/t/202), solidcore#3318). It must give a valid
/// body that weighs less than the solid.
#[test]
fn shell_of_a_box_with_a_lofted_tunnel() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 80, "width": 50, "height": 30, "corner": [-30, -25, 0], "body_name": "Body1"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [50, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "A"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 15], "radius": 8}));
    run(&mut s, "sketch.finish", json!({}));
    let tilt = std::f64::consts::FRAC_1_SQRT_2;
    run(&mut s, "sketch.create", json!({"plane": {"origin": [25, 0, 18], "x_dir": [0, 1, 0], "y_dir": [tilt, 0, tilt]}, "name": "B"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 9}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "C"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}));
    run(&mut s, "sketch.finish", json!({}));
    let sections = json!([{"sketch": "A", "profiles": [0]}, {"sketch": "B", "profiles": [0]}, {"sketch": "C", "profiles": [0]}]);
    run(&mut s, "solid.loft", json!({"sections": sections, "operation": "cut", "targets": ["Body1"]}));
    let solid = volume(&s);
    run(&mut s, "solid.shell", json!({"body": "Body1", "faces": [[-20, 20, 30]], "thickness": "2 mm"}));
    let state = s.model.state();
    for b in &state.bodies {
        assert!(b.body.validity().is_empty(), "{:?}", b.body.validity());
    }
    let shelled = volume(&s);
    assert!(shelled > 0.0 && shelled < solid, "{shelled} vs {solid}");
}

/// [T-5172](https://tickets.solidcraft.io/t/5172)'s sections and rails (CC0 test case): two
/// 50 mm circles, one on XY and one on a plane at the end of a 90° arc on XZ (features 2 and 5),
/// and two 3-point arc rails between them (feature 6, curves `a1` and `a2`).
fn railed_loft_sketches(s: &mut Session) {
    let feature = |s: &mut Session, f: serde_json::Value| run(s, "timeline.add", json!({ "feature": f }));
    let circle = |id: u32, name: &str, plane: serde_json::Value| {
        json!({"id": id, "name": name, "type": "sketch", "plane": plane, "sketch": {
        "points": [{"id": "origin", "pos": [0.0, 0.0], "fixed": true}, {"id": "c1.center", "pos": [0.0, 0.0], "fixed": false}],
        "curves": [{"id": "c1", "type": "circle", "c": 1, "r": 25.0, "construction": false}],
        "constraints": [{"id": "k1", "type": "coincident", "p": 0, "q": 1}], "counters": {"c": 1, "k": 1}}})
    };
    feature(s, circle(2, "Sketch1", json!({"type": "origin", "name": "XY"})));
    feature(
        s,
        json!({"id": 3, "name": "Sketch2", "type": "sketch", "plane": {"type": "flipped", "base": {"type": "origin", "name": "XZ"}}, "sketch": {
        "points": [{"id": "origin", "pos": [0.0, 0.0], "fixed": true}, {"id": "a1.end", "pos": [75.0, 75.0], "fixed": false},
            {"id": "a1.center", "pos": [75.0, 0.0], "fixed": false}],
        "curves": [{"id": "a1", "type": "arc", "a": 1, "b": 0, "c": 2, "reversed": true, "construction": false}],
        "constraints": [], "counters": {"a": 1}}}),
    );
    feature(
        s,
        json!({"id": 4, "name": "Plane1", "type": "construction_plane",
        "plane": {"type": "along_path", "path": {"type": "sketch_curve", "sketch": 3, "curve": "a1"}, "t": "0"}}),
    );
    feature(s, circle(5, "Sketch3", json!({"type": "flipped", "about_y": true, "base": {"type": "construction", "feature": 4}})));
    feature(
        s,
        json!({"id": 6, "name": "Sketch4", "type": "sketch", "plane": {"type": "flipped", "base": {"type": "origin", "name": "XZ"}}, "sketch": {
        "points": [{"id": "origin", "pos": [0.0, 0.0], "fixed": true},
            {"id": "p1", "pos": [75.0, 49.9999999999], "fixed": true, "link": "j1"},
            {"id": "p2", "pos": [75.0, 100.0000000001], "fixed": true, "link": "j1"},
            {"id": "p3", "pos": [25.000000000100002, 0.0], "fixed": true, "link": "j2"},
            {"id": "p4", "pos": [-25.000000000100005, 0.0], "fixed": true, "link": "j2"},
            {"id": "a1.center", "pos": [94.99999999941666, -19.99999999941665], "fixed": false},
            {"id": "a2.center", "pos": [43.891304347925924, 31.108695652074065], "fixed": false}],
        "curves": [{"id": "l1", "type": "line", "a": 1, "b": 2, "link": "j1", "construction": false},
            {"id": "l2", "type": "line", "a": 3, "b": 4, "link": "j2", "construction": false},
            {"id": "a1", "type": "arc", "a": 1, "b": 3, "c": 5, "reversed": true, "construction": false},
            {"id": "a2", "type": "arc", "a": 2, "b": 4, "c": 6, "reversed": true, "construction": false}],
        "links": [{"id": "j1", "kind": "project", "source": {"type": "sketch_curve", "sketch": 5, "curve": "c1"}},
            {"id": "j2", "kind": "project", "source": {"type": "sketch_curve", "sketch": 2, "curve": "c1"}}],
        "constraints": [], "counters": {"a": 2, "j": 2, "l": 2, "p": 4}}}),
    );
}

/// [T-5172](https://tickets.solidcraft.io/t/5172): a loft between its two circles guided by its
/// two rails ([`railed_loft_sketches`]), shelled 2 mm with its far end (on the plane) open, or
/// both ends open. The shell built, but its floor's rim vertex stayed 3e-8 beside the offset
/// loft's seam and the check refused it ("Face Near missing Seam", the
/// [T-202](https://tickets.solidcraft.io/t/202) group, solidcore#3318): moving that vertex onto
/// the seam waited on a bound of the seam against its old curve that gave up past the edge's
/// tolerance. Each shell is one valid
/// closed body lighter than the loft.
#[test]
fn shell_of_a_railed_loft_open_at_its_far_end() {
    let lofted = || {
        let mut s = crate::session();
        railed_loft_sketches(&mut s);
        let feature = |s: &mut Session, f: serde_json::Value| run(s, "timeline.add", json!({ "feature": f }));
        feature(
            &mut s,
            json!({"id": 7, "name": "Loft1", "type": "loft", "operation": "new_body", "body_names": ["Body1"],
            "sections": [{"sketch": 2, "profiles": {"type": "curves", "loops": [["c1"]], "sides": [[{"curve": "c1", "side": "inside"}]]}},
                {"sketch": 5, "profiles": {"type": "curves", "loops": [["c1"]], "sides": [[{"curve": "c1", "side": "inside"}]]}}],
            "rails": [{"sketch": 6, "curves": ["a2"]}, {"sketch": 6, "curves": ["a1"]}]}),
        );
        sound(&s);
        s
    };
    let far_end = [75.0, 8.371383540684064, 76.49014543438062];
    for faces in [json!([far_end]), json!([[10.0, 0.0, 0.0], far_end])] {
        let mut s = lofted();
        let solid = volume(&s);
        run(&mut s, "solid.shell", json!({"body": "Body1", "faces": faces, "thickness": "2 mm", "tangent_chain": true}));
        sound(&s);
        let shelled = volume(&s);
        assert!(shelled > 0.0 && shelled < solid, "{faces}: {shelled} vs {solid}");
    }
}

/// The same railed loft built as a surface loft, two patches and a stitch, as in the
/// [T-202](https://tickets.solidcraft.io/t/202) group's lofts: the stitch splits each end
/// circle where a rail meets it, so the floor's rim is two edges that both end at the vertex
/// beside the offset loft's seam. Moving that vertex onto the seam asked for one closed rim
/// edge and gave up, so the check refused the shell ("Face Near missing Seam") with the far
/// end open and with the near end open. Each shell is one valid closed body lighter than the
/// stitched solid.
#[test]
fn shell_of_a_stitched_railed_loft_with_split_rims() {
    for faces in [json!([[75.0, 8.371383540684064, 76.49014543438062]]), json!([[10.0, 0.0, 0.0]])] {
        let mut s = crate::session();
        railed_loft_sketches(&mut s);
        let feature = |s: &mut Session, f: serde_json::Value| run(s, "timeline.add", json!({ "feature": f }));
        feature(
            &mut s,
            json!({"id": 7, "name": "SurfaceLoft1", "type": "surface_loft", "body_names": ["Body2"],
            "sections": [{"sketch": 2, "curves": ["c1"]}, {"sketch": 5, "curves": ["c1"]}],
            "rails": [{"sketch": 6, "curves": ["a2"]}, {"sketch": 6, "curves": ["a1"]}]}),
        );
        for (id, sketch) in [(8, 2), (9, 5)] {
            feature(
                &mut s,
                json!({"id": id, "name": format!("Patch{}", id - 7), "type": "patch", "body_names": [format!("Body{}", id - 5)],
                "sketch": sketch, "profiles": {"type": "curves", "loops": [["c1"]]}}),
            );
        }
        feature(&mut s, json!({"id": 10, "name": "Stitch1", "type": "stitch", "bodies": ["Body2", "Body3", "Body4"], "tolerance": "0"}));
        sound(&s);
        let solid = volume(&s);
        run(&mut s, "solid.shell", json!({"body": "Body2", "faces": faces, "thickness": "2 mm", "tangent_chain": true}));
        sound(&s);
        let shelled = volume(&s);
        assert!(shelled > 0.0 && shelled < solid, "{faces}: {shelled} vs {solid}");
    }
}

/// #24206: a 40 × 20 × 10 block with one spline wall whose knots end in five triple breaks
/// 1.2e-8 apart, shelled 1.5 mm with the top open. The breaks are a rounding under the knot
/// clean-up's distance, and the shell extends the wall's offset on them.
///
/// The wall is the cubic with points (40, 20), (33, 26), (20, 14), (8, 27), (0, 20) and one knot
/// at its middle; the area under it is 870.7 mm² by the integral of its two Bezier pieces, so the
/// block is 8707 mm³. 2794.751476 mm³ is the shell 0.69.0 builds of the same wall with the clean
/// knot vector.
#[test]
fn a_shell_of_a_wall_with_very_close_breaks_builds() {
    let step = include_str!("../src/tests/fixtures/shell-close-knot-wall.step");
    let imported = solidcraft_io::step_import_feature(step.as_bytes(), "wall.step").expect("the STEP reads");
    let mut doc = solidcraft_doc::Document::new("Close breaks");
    let feature = doc.add_feature(imported.kind, None).expect("the import is added");
    doc.feature_mut(feature).expect("the import").body_names = imported.body_names;
    let mut s = crate::session_new(doc);
    let solid = volume(&s);
    assert!((solid - 8707.0).abs() < 1e-6, "block: {solid}");
    run(&mut s, "solid.shell", json!({"faces": [[20, 5, 10]], "thickness": 1.5}));
    sound(&s);
    let got = volume(&s);
    assert!((got - 2_794.751_476).abs() < 1e-5, "shell volume {got}");
}

/// #24206: a 40 × 20 × 10 block with one quadratic spline wall whose two double breaks are
/// 1.67e-9 apart, just before its end: closer than the knot clean-up can spread them.
///
/// The block is 40 × 20 × 10 = 8000 mm³. The wall bulges from y = 20 as the quadratic with
/// points (40, 20), (22, 26), (0, 20), whose height is 3 mm at its middle; the area under a
/// parabola's arc over its 40 mm chord is 2/3 × 40 × 3 = 80 mm², times 10 = 800 mm³.
#[test]
fn a_wall_with_close_breaks_before_its_end_imports() {
    let step = include_str!("../src/tests/fixtures/shell-close-knot-quadratic-wall.step");
    let imported = solidcraft_io::step_import_feature(step.as_bytes(), "wall.step").expect("the STEP reads");
    let mut doc = solidcraft_doc::Document::new("Close breaks at the end");
    let feature = doc.add_feature(imported.kind, None).expect("the import is added");
    doc.feature_mut(feature).expect("the import").body_names = imported.body_names;
    let s = crate::session_new(doc);
    sound(&s);
    let solid = volume(&s);
    assert!((solid - 8800.0).abs() < 1e-6, "block: {solid}");
}

/// #38068: `shell-hairline-chamfer.step` is a 12 × 17.4 × 44.1 block with a 0.006 chamfer on one
/// upright corner. Its points are stated up to 0.006 mm off the places where the edges meet, so
/// the two at each end of the chamfer reach each other, 0.0085 mm apart. A closed shell of 0.82
/// keeps the chamfer all the same: a shell doesn't touch the outside of the part.
///
/// The block has 15 edges. The sides beside the chamfer, moved in by 0.82, meet 1.155 mm from its
/// face, farther than the wall, so the cavity is a box of 12 edges, 10.36 × 15.76 × 42.46. That
/// leaves 12 × 17.4 × 44.1 − 0.006² / 2 × 44.1 − 10.36 × 15.76 × 42.46 = 2275.48215 mm³.
/// The chamfer itself is 0.006² / 2 × 44.1 = 0.00079 mm³, and its points are loose, so the volume
/// is held to 0.0002: a shell that loses the chamfer is four times that off.
#[test]
fn a_shell_keeps_a_hairline_chamfer_of_the_part() {
    let step = include_str!("../src/tests/fixtures/shell-hairline-chamfer.step");
    let imported = solidcraft_io::step_import_feature(step.as_bytes(), "block.step").expect("the STEP reads");
    let mut doc = solidcraft_doc::Document::new("Hairline chamfer");
    let feature = doc.add_feature(imported.kind, None).expect("the import is added");
    doc.feature_mut(feature).expect("the import").body_names = imported.body_names;
    let mut s = crate::session_new(doc);
    let edges = |s: &Session| s.model.state().bodies.first().expect("the block").body.edge_count();
    assert_eq!(edges(&s), 15, "the block's edges");
    run(&mut s, "solid.shell", json!({"faces": [], "thickness": 0.82}));
    assert_eq!(edges(&s), 27, "the shell's edges");
    let want = 12.0 * 17.4 * 44.1 - 0.006 * 0.006 / 2.0 * 44.1 - 10.36 * 15.76 * 42.46;
    let got = volume(&s);
    assert!((got - want).abs() < 2e-4, "shell volume {got}, not {want}");
}

/// `shell-close-knot-quadratic-wall-0.69.0.sc` was saved by the SolidCraft 0.69.0 release CLI:
/// the block of `shell-close-knot-quadratic-wall.step`, imported. 0.69.0 refused a shell of it.
/// Opened now it is the same 8800 mm³, and it shells 1.5 mm with the top open.
///
/// By hand: the wall is the parabola (x, y) = (40 − 36u − 4u², 20 + 12u(1 − u)) for u from 0 to 1.
/// The cavity is 10 − 1.5 = 8.5 mm deep, and its section lies between y = 1.5, x = 1.5,
/// x = 38.5 and the parabola moved 1.5 mm along its inward normal,
/// (x, y) + 1.5 (−y′, x′) / √(x′² + y′²), with x′ = −36 − 8u and y′ = 12 − 24u. That curve
/// reaches x = 38.5 at u = 0.029167 and x = 1.5 at u = 0.974428, and the integral of y − 1.5
/// over x between them, taken numerically, is 707.614943 mm². So the shell is
/// 8800 − 8.5 × 707.614943 = 2785.272986 mm³.
#[test]
fn a_wall_with_close_breaks_saved_by_0_69_0_opens_and_shells() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shell-close-knot-quadratic-wall-0.69.0.sc");
    let mut s = crate::session();
    s.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut s, "doc.open", json!({"path": path}));
    let said = s.settle_recheck(true);
    assert!(said.is_empty(), "{said:?}");
    sound(&s);
    let solid = volume(&s);
    assert!((solid - 8800.0).abs() < 1e-6, "block: {solid}");
    run(&mut s, "solid.shell", json!({"faces": [[20, 5, 10]], "thickness": 1.5}));
    sound(&s);
    let got = volume(&s);
    assert!((got - 2_785.272_986).abs() < 1e-4, "shell volume {got}");
}

/// A cylinder cut through the wall of a closed shell into its void (#20766).
/// SMLib boolean difference creates cellular decomposition in void space outside
/// the solid; the export must omit void-void partition faces rather than failing.
#[test]
fn cut_into_shelled_spline_extrusion_void() {
    let mut s = crate::session();
    s.param_check = solidcraft_engine::schema::ParamCheck::Strict;
    run(&mut s, "sketch.create", json!({"name": "Outline", "plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
    run(
        &mut s,
        "sketch.spline.fit_point",
        json!({"periodic": true, "points": [[30.0, 0.0], [22.7, 15.1], [0.0, 18.0], [-22.7, 15.1], [-30.0, 0.0], [-19.7, -13.1], [-0.0, -22.0], [19.7, -13.1]]}),
    );
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Outline", "distance": 25.0, "operation": "new", "body_name": "Part"}));
    run(&mut s, "solid.shell", json!({"faces": [], "thickness": 1.9, "body": "Part"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 1.9, "height": 12.5, "base": [30.073191071849813, 1.8963088922587372, 12.5], "axis": "Z", "operation": "cut", "targets": ["Part"]}),
    );
    let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{errors:?}");
    let state = s.model.state();
    assert_eq!(state.bodies.len(), 1);
    assert!(state.bodies[0].body.validity().is_empty(), "{:?}", state.bodies[0].body.validity());
}

/// #20539: a loft from a Ø40 circle on XZ to a 40 × 16 slot (centres ±20, radius 8) 40 mm
/// along y, both sketches flipped about x, shelled 2 mm with the slot's end face open. It built
/// on 0.44.1 and was refused from 0.45.0 by SMLib's check (`Bad CurveCusp` on a 2D trim). It must
/// give one closed, valid body that weighs less than the loft.
#[test]
fn shell_of_a_circle_to_slot_loft_open_at_the_slot() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "flip": "x"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 20.0}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "construct.plane.offset", json!({"base": "XZ", "offset": "40"}));
    run(&mut s, "sketch.create", json!({"plane": "Plane1", "flip": "x"}));
    run(&mut s, "sketch.slot.center_to_center", json!({"p0": [-20.0, 0], "p1": [20.0, 0], "width": 16.0}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": 1}, {"sketch": 3}]}));
    let solid = volume(&s);
    run(&mut s, "solid.shell", json!({"body": "Body1", "faces": [[0, 40.0, 0]], "thickness": "2 mm", "tangent_chain": true}));
    sound(&s);
    let shelled = volume(&s);
    assert!(shelled > 0.0 && shelled < solid, "{shelled} vs {solid}");
}

/// Refs #2178: removing the top after a negative-taper extrusion used to lose the face pick.
/// The comment's reduced recipe keeps the reported 12 mm wall and off-centre top pick.
#[test]
fn shell_after_negative_taper_keeps_the_top_face_pick() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Sketch1"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [90, 0], [90, 110], [0, 110]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Sketch1", "distance": 50, "taper": "-20 deg"}));
    run(
        &mut s,
        "solid.shell",
        json!({"faces": [[44.98294169942642, 56.071878467707336, 49.99999999999997]], "tangent_chain": true, "thickness": "12 mm"}),
    );
    sound(&s);

    // At height z, the outside rectangle is (90 - 2kz) × (110 - 2kz), k = tan(20°).
    // An inward normal offset t moves each sloping wall horizontally by t/cos(20°).
    // The cavity begins at z = t and reaches the open top at z = 50. Integrate the
    // two quadratic cross-sections, then subtract the cavity from the outside.
    let angle = 20.0_f64.to_radians();
    let k = cad_geom::det::tan(angle);
    let inset = 12.0 / cad_geom::det::cos(angle);
    let integral = |a: f64, b: f64, z: f64| a * b * z - k * (a + b) * z * z + 4.0 * k * k * (z * z * z) / 3.0;
    let cavity = integral(90.0 - 2.0 * inset, 110.0 - 2.0 * inset, 50.0) - integral(90.0 - 2.0 * inset, 110.0 - 2.0 * inset, 12.0);
    let want = integral(90.0, 110.0, 50.0) - cavity;
    let got = volume(&s);
    assert!((got - want).abs() < 1e-6 * want, "shell volume {got}, want {want}");
}

/// Refs #18574: the step between touching pads must survive a closed shell.
#[test]
fn closed_shell_keeps_touching_pads_of_different_heights_solid() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 25, "corner": [-30, -20, 0], "body_name": "Part"}));
    run(
        &mut s,
        "solid.box",
        json!({"length": 4.8, "width": 4.8, "height": 4.8, "corner": [-2.4, -2.4, 25], "operation": "join", "targets": ["Part"]}),
    );
    run(
        &mut s,
        "solid.box",
        json!({"length": 4.8, "width": 4.8, "height": 5.8, "corner": [-2.4, 2.4, 25], "operation": "join", "targets": ["Part"]}),
    );
    run(&mut s, "solid.shell", json!({"faces": [], "thickness": 3, "body": "Part"}));
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{errors:?}");
    let state = s.model.state();
    assert_eq!(state.bodies.len(), 1);
    let body = &state.bodies[0].body;
    // A closed shell has the outer boundary and a separate inner cavity boundary.
    assert_eq!(body.shell_count(), 2);
    assert!(body.validity().is_empty(), "{:?}", body.validity());
    // Both pads are narrower than twice the wall, so they remain solid. Only
    // the block contributes a cavity: (60-6) × (40-6) × (25-6).
    let want = 60.0 * 40.0 * 25.0 + 4.8 * 4.8 * (4.8 + 5.8) - 54.0 * 34.0 * 19.0;
    let got = volume(&s);
    assert!((got - want).abs() < 1e-6, "volume {got}, expected {want}");
}

/// Refs #5412: deleting a thin shell must allow a thicker shell on the same prism.
#[test]
fn triangle_shell_can_be_deleted_and_reapplied_thicker() {
    let mut s = crate::session();
    let root3 = 1.7320508075688772_f64;
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[0.0, 0.0], [20.0, 0.0], [10.0, 10.0 * root3]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "10 mm"}));
    run(&mut s, "solid.shell", json!({"faces": [[10.0, 5.0, 10.0]], "thickness": "0.5 mm", "name": "FirstShell"}));
    sound(&s);
    run(&mut s, "timeline.delete", json!({"feature": "FirstShell"}));
    run(&mut s, "solid.shell", json!({"faces": [[10.0, 5.0, 10.0]], "thickness": "2 mm"}));
    sound(&s);
    // An inward offset t shortens each side by 2 sqrt(3) t; the floor is t thick.
    let inner_side = 20.0 - 4.0 * root3;
    let want = 1000.0 * root3 - root3 / 4.0 * inner_side * inner_side * 8.0;
    assert!((volume(&s) - want).abs() < 1e-6 * want);
}

/// Refs #9722: shell the attached design's two cylinders joined by a conical loft.
/// The recreated attachment uses a 6.35 mm gap (the original prose says 12.7).
#[test]
fn shell_two_cylinders_joined_by_a_short_conical_loft() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Lower"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 50.8}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Lower", "distance": -25.4, "operation": "new_body"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 6.35, "name": "Upper"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 47.625}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Upper", "distance": 38.1, "operation": "new_body"}));
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": "Upper"}, {"sketch": "Lower"}], "operation": "join"}));
    run(&mut s, "solid.shell", json!({"body": "Body1", "faces": [[0, 0, 44.45], [0, 0, -25.4]], "tangent_chain": true, "thickness": 3.175}));
    sound(&s);
    // Outer solid: cylinder r 50.8 over z -25.4..0, cone r 50.8 -> 47.625 over 0..6.35
    // (slope 0.5), cylinder r 47.625 over 6.35..44.45. Both end caps are open, so the
    // inner surface is each wall offset 3.175 mm along its normal: cylinders r 47.625
    // and r 44.45, and the cone moved inward radially by 3.175 * sqrt(1.25), giving
    // r = a - 0.5 z with a = 50.8 - 3.175 * sqrt(1.25). It meets the inner cylinders at
    // z1 = 2 (a - 47.625) and z2 = 2 (a - 44.45).
    let pi = std::f64::consts::PI;
    let frustum = |r1: f64, r2: f64, h: f64| pi * h * (r1 * r1 + r1 * r2 + r2 * r2) / 3.0;
    let outer = pi * 50.8 * 50.8 * 25.4 + frustum(50.8, 47.625, 6.35) + pi * 47.625 * 47.625 * 38.1;
    let a = 50.8 - 3.175 * 1.25_f64.sqrt();
    let (z1, z2) = (2.0 * (a - 47.625), 2.0 * (a - 44.45));
    let inner = pi * 47.625 * 47.625 * (z1 + 25.4) + frustum(47.625, 44.45, z2 - z1) + pi * 44.45 * 44.45 * (44.45 - z2);
    let want = outer - inner;
    let got = volume(&s);
    assert!((got - want).abs() < 1e-6 * want, "shell volume {got}, want {want}");
}

/// #4567: the pole is on the curved wall, not a planar bottom cap. Opening it
/// removes the wall; opening the actual cap at y=46 keeps the wall instead.
#[test]
fn revolved_spline_shell_distinguishes_wall_pole_from_cap() {
    for (pick, opens_wall) in [(json!([[0, 0, 0]]), true), (json!([[0, 46, 0]]), false)] {
        let mut s = crate::session();
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.spline.fit_point", json!({"points": [[0,0],[14,3],[22,14],[22,26],[14,36],[6,40],[6,46]]}));
        run(&mut s, "sketch.line", json!({"points": [[6,46],[0,46]]}));
        run(&mut s, "sketch.line", json!({"points": [[0,46],[0,0]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.revolve", json!({"axis": "y", "angle": "360 deg"}));
        run(&mut s, "solid.shell", json!({"faces": pick, "thickness": "2 mm"}));
        sound(&s);
        let state = s.model.state();
        let body = &state.bodies[0].body;
        // Exact point classification: a point in the wide wall survives only
        // when the cap was opened. No display mesh is used for this decision.
        assert_eq!(
            body.classify_point(cad_values::Vec3::new(22.0, 20.0, 0.0)).unwrap(),
            if opens_wall { solidcraft_kernel::PointClass::Outside } else { solidcraft_kernel::PointClass::Inside }
        );
    }
}

/// #32524: a block 40 × 40 × 20 (23000 less its cavity) with a closed cavity in it. The Shell
/// took the outer shell's inset and the cavity's together and left the cavity's own walls out,
/// so the cavity came back full of material. The body is shelled shell by shell now: the block's
/// own shell, a skin of the wall's thickness round the cavity as far as the block reaches, and
/// the cavity empty.
///
/// Box cavity 30 × 30 × 10 with 5 mm round it (cavity 9000):
/// - wall 1, closed: outer wall 32000 − 38 · 38 · 18 = 6008, skin 32 · 32 · 12 − 9000 = 3288,
///   together 9296;
/// - wall 1, top open: outer wall 32000 − 38 · 38 · 19 = 4564, with the skin 7852;
/// - wall 3, top open: the skin (36 × 36 × 16 from z 2 to 18) and the wall (hollow 34 × 34 from
///   z 3 to 20) run into each other; only the layer z 18 to 20 of the hollow is farther than
///   3 mm from every face that stays: 23000 − 34 · 34 · 2 = 20688.
///
/// Ball cavity R 3 at the block's middle, wall 1, top open: outer wall 4564 and a skin
/// 4π/3 · (4³ − 3³) = 154.98524…, 4718.98524….
#[test]
fn shell_keeps_a_closed_cavity_of_the_body_empty() {
    // Each disconnected material region becomes a valid body; cavity voids stay empty.
    let valid = |s: &Session| {
        let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
        assert!(errors.is_empty(), "{errors:?}");
        let st = s.model.state();
        for body in &st.bodies {
            assert!(body.body.validity().is_empty(), "{:?}", body.body.validity());
            assert_eq!(body.body.material_region_count(), 1);
        }
    };
    let block = |s: &mut Session| {
        run(s, "solid.box", json!({"corner": [-20, -20, 0], "length": 40, "width": 40, "height": 20, "operation": "new", "body_name": "Part"}))
    };
    let top = json!([[0, 0, 20]]);
    for (wall, faces, want) in [(1.0, json!([]), 9296.0), (1.0, top.clone(), 7852.0), (3.0, top.clone(), 20688.0)] {
        let mut s = crate::session();
        block(&mut s);
        run(&mut s, "solid.box", json!({"corner": [-15, -15, 5], "length": 30, "width": 30, "height": 10, "operation": "cut", "targets": ["Part"]}));
        run(&mut s, "solid.shell", json!({"faces": faces, "thickness": wall}));
        valid(&s);
        assert_eq!(s.model.state().bodies.len(), if wall < 3.0 { 2 } else { 1 });
        let got = volume(&s);
        assert!((got - want).abs() < 1e-6 * want, "wall {wall}, open {faces}: shell volume {got}, want {want}");
        // The middle of the old cavity is empty.
        let state = s.model.state();
        let body = &state.bodies[0].body;
        assert_eq!(body.classify_point(cad_values::Vec3::new(0.0, 0.0, 10.0)).unwrap(), solidcraft_kernel::PointClass::Outside, "wall {wall}");
    }
    // Two cavities 1 mm apart, each 14.5 × 30 × 10, and a wall of 1.5 with no face open: the
    // skin of each reaches 0.5 mm into the other, and both stay empty. Outer wall
    // 32000 − 37 · 37 · 17 = 8727; the two skins together fill 33 × 33 × 13 = 14157 less the
    // cavities' 8700, 5457, clear of the wall: 14184.
    let mut s = crate::session();
    block(&mut s);
    for x in [-15.0, 0.5] {
        run(&mut s, "solid.box", json!({"corner": [x, -15, 5], "length": 14.5, "width": 30, "height": 10, "operation": "cut", "targets": ["Part"]}));
    }
    run(&mut s, "solid.shell", json!({"faces": [], "thickness": 1.5}));
    valid(&s);
    let got = volume(&s);
    assert!((got - 14184.0).abs() < 1e-6 * 14184.0, "two cavities: shell volume {got}, want 14184");
    for (x, want) in [
        (-0.75, solidcraft_kernel::PointClass::Outside),
        (-8.0, solidcraft_kernel::PointClass::Outside),
        (0.75, solidcraft_kernel::PointClass::Outside),
        (8.0, solidcraft_kernel::PointClass::Outside),
        (0.0, solidcraft_kernel::PointClass::Inside),
    ] {
        let state = s.model.state();
        let class = if state
            .bodies
            .iter()
            .any(|b| b.body.classify_point(cad_values::Vec3::new(x, 0.0, 10.0)).unwrap() == solidcraft_kernel::PointClass::Inside)
        {
            solidcraft_kernel::PointClass::Inside
        } else {
            solidcraft_kernel::PointClass::Outside
        };
        assert_eq!(class, want, "x {x}");
    }

    let mut s = crate::session();
    block(&mut s);
    run(&mut s, "solid.sphere", json!({"center": [0, 0, 10], "radius": 3, "operation": "cut", "targets": ["Part"]}));
    run(&mut s, "solid.shell", json!({"faces": top, "thickness": 1}));
    valid(&s);
    let want = 4564.0 + 4.0 * std::f64::consts::PI / 3.0 * (64.0 - 27.0);
    let got = volume(&s);
    assert!((got - want).abs() < 1e-6 * want, "ball cavity: shell volume {got}, want {want}");
}

/// #14741: a 100 × 100 × 30 box shelled 3 mm with its top open, a 25.5 × 25.5 pillar on its floor
/// (z 3 to 28), and the pillar shelled 2 mm with its top open: its hollow is 21.5 × 21.5 from z 2,
/// and what is left of its top is the ring round the mouth. A second shell, Both and 2 mm, was
/// refused because "the walls would meet along a line", whatever was picked.
///
/// - A pick in the mouth is on no face, at any thickness and in every direction.
/// - Opened at the ring, Both puts 1 mm inside, from each side of the pillar's 2 mm wall:
///   2 − 2 · 1 = 0 is left between them, so an inside wall must be thinner than 1 mm.
/// - Both and 1 mm fits, 0.5 mm each way. The body grown by 0.5 (the ring stays at z 28) is
///   101² · 31 − 93² · 27 + 26.5² · 24.5 − 20.5² · 25.5 = 89196.75, and the hollow, the body
///   drawn in by 0.5, is 99² · 29 − 95² · 27 + 24.5² · 25.5 − 22.5² · 26.5 = 42444.75:
///   46752 mm³ of wall. The open ring parts the pillar's lining from the rest, so it is two
///   bodies: the lining is 22.5² · 26.5 − 20.5² · 25.5 = 2699.25, the rest 44052.75.
/// - Before its own shell the pillar takes the 2 mm: grown by 1 the body is
///   102² · 32 − 92² · 27 + 27.5² · 24 = 122550, and the hollow is
///   98² · 28 − 96² · 27 + 23.5² · 26 = 34438.5: 88111.5 mm³ of wall.
#[test]
fn a_second_shell_both_ways_builds_or_names_the_wall_that_fits() {
    let part = |shelled: bool| {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"corner": [-50, -50, 0], "length": 100, "width": 100, "height": 30, "body_name": "Part"}));
        run(&mut s, "solid.shell", json!({"faces": [[0, 0, 30]], "thickness": 3}));
        let pillar = json!({"corner": [-12.75, -12.75, 3], "length": 25.5, "width": 25.5, "height": 25, "operation": "join", "targets": ["Part"]});
        run(&mut s, "solid.box", pillar);
        if shelled {
            run(&mut s, "solid.shell", json!({"faces": [[3, -5, 28]], "thickness": 2}));
        }
        s
    };
    let shell = |at: [f64; 3], thickness: f64, direction: &str| json!({"body": "Part", "faces": [at], "thickness": thickness, "direction": direction, "tangent_chain": true});
    let (mouth, ring) = ([7.42, -6.51, 28.0], [11.75, 0.0, 28.0]);

    let mut s = part(true);
    let before = s.doc.to_json();
    for (direction, thickness) in [("both", 2.0), ("both", 1.0), ("outside", 2.0), ("inside", 0.5)] {
        let error = s.execute("solid.shell", &shell(mouth, thickness, direction)).unwrap_err().to_string();
        assert!(
            error.contains("no face at [7.42, -6.51, 28]") && error.contains("pick a face the body still has"),
            "{direction} {thickness}: {error}"
        );
        assert_eq!(s.doc.to_json(), before, "a refused shell must preserve the design");
    }
    let error = s.execute("solid.shell", &shell(ring, 2.0, "both")).unwrap_err().to_string();
    // 1 mm is exactly half the pillar's 2 mm wall, which the kernel names as such.
    assert!(error.contains("exactly half the width between two opposite faces") && error.contains("than 1 mm"), "{error}");
    assert!(error.contains("for Both, enter twice as much, and go thinner, not thicker"), "{error}");
    assert_eq!(s.doc.to_json(), before, "a refused shell must preserve the design");

    for (shelled, at, thickness, want) in [(true, ring, 1.0, vec![2699.25, 44052.75]), (false, mouth, 2.0, vec![88111.5])] {
        let mut s = part(shelled);
        run(&mut s, "solid.shell", shell(at, thickness, "both"));
        let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
        assert!(errors.is_empty(), "{errors:?}");
        let state = s.model.state();
        for body in &state.bodies {
            assert!(body.body.validity().is_empty(), "{:?}", body.body.validity());
            assert!(body.body.is_manifold_solid().unwrap(), "closed");
        }
        let mut got: Vec<f64> = state.bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).collect();
        got.sort_by(f64::total_cmp);
        assert_eq!(got.len(), want.len(), "thickness {thickness}: {got:?}, want {want:?}");
        assert!(got.iter().zip(&want).all(|(g, w)| (g - w).abs() < 1e-6 * w), "thickness {thickness}: shell volumes {got:?}, want {want:?}");
    }
}

/// `shell-cavity-0.64.0.sc` was saved by the SolidCraft 0.64.0 release CLI: the 40 × 40 × 20
/// block with the 30 × 30 × 10 cavity, shelled 1 mm with no face open, when the shell filled the
/// cavity (#32524): 18296 mm³. Opened now, the rebuild says the part came out differently and
/// keeps it as saved; Undo shows it rebuilt, the cavity empty, 9296 mm³.
#[test]
fn a_shell_over_a_cavity_saved_by_0_64_0_says_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shell-cavity-0.64.0.sc");
    let mut opened = crate::session();
    opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut opened, "doc.open", json!({"path": path}));
    let near = |got: f64, want: f64| (got - want).abs() < 1e-6 * want;
    let saved = volume(&opened);
    assert!(near(saved, 18296.0), "shown as 0.64.0 saved it at first: {saved}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Part came out differently"), "{said}");
    assert_eq!(opened.model.state().bodies.len(), 1, "only the saved whole remains");
    let kept = volume(&opened);
    assert!(near(kept, 18296.0), "kept as saved: {kept}");
    run(&mut opened, "edit.undo", json!({}));
    assert_eq!(opened.model.state().bodies.len(), 2, "outer wall and disconnected cavity skin");
    let rebuilt = volume(&opened);
    assert!(near(rebuilt, 9296.0), "{rebuilt}");
}

/// `shell-loft-both-ends-open-0.69.0.sc` was saved by the SolidCraft 0.69.0 release CLI: the
/// #20595 loft (`tests/step-regressions/shell_ruled_loft_circle_to_slot.step`) shelled 3 mm
/// inward with both end planes open, 42844.095 mm³, saved in this folder so that it names the
/// STEP by its path in the repository. #34749 mates the seam the stitch left
/// apart and bridges its outline's gaps, which gives this shell 42839.312 mm³: 4.8 mm³ less, on
/// the smooth curve the walls from 2 to 4 mm follow, where 0.69.0's value sat above it
/// (@bherbruck's check on #34749). Opened now, it shows 0.69.0's tube at first; the rebuild then
/// says the tube came out differently and shows this build's, as an open does for a body of a
/// linked part (`cmd/open_saved_model.rs`'s notes).
#[test]
fn a_loft_shelled_with_both_ends_open_saved_by_0_69_0_says_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shell-loft-both-ends-open-0.69.0.sc");
    let mut opened = crate::session();
    opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut opened, "doc.open", json!({"path": path}));
    let near = |got: f64, want: f64| (got - want).abs() < 1e-6 * want;
    let saved = volume(&opened);
    assert!(near(saved, 42844.095), "shown as 0.69.0 saved it at first: {saved}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert_eq!(opened.model.state().bodies.len(), 1, "one tube");
    let rebuilt = volume(&opened);
    assert!(near(rebuilt, 42839.312), "rebuilt by this build: {rebuilt}");
}

/// #20595: shells of a loft from a circle to a rounded rectangle whose neighbouring side faces
/// are tangent only within the tangency tolerance (a few tenths of a degree apart along their
/// long edges; `tests/step-regressions/shell_ruled_loft_circle_to_slot.step`). Every wall from 1
/// to 5 mm must build one closed sound body whose volume lies within the wall times the
/// outside it lines (the walls narrow inward, so a little less); 2.5 and 3 mm were refused
/// (edge tolerance over the B-rep's), 3.8 and 4 mm as an ambiguous bridge because the surface
/// intersector returned one section twice (#34749), 5 mm by SMLib's test #13 on two offset trims
/// bent within their tolerance and then on the merge of two planar faces after it (#34749), and
/// 2 mm must not break while they are fixed. A 30 mm wall, wider than the circle's radius of 25 mm, cannot fit: it is refused as
/// too thick, and a thinner wall the refusal names must build. No wall is refused
/// for an edge or vertex tolerance past the B-rep's (SMLib's tests #59 and #82), which the
/// second try with mated tangent edges is for. Every case is run and every failure listed
/// together, so one run shows the whole state.
#[test]
fn shells_of_a_loft_with_nearly_tangent_sides_build_at_every_wall() {
    const FILE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/step-regressions/shell_ruled_loft_circle_to_slot.step");
    let shell = |t: f64| -> Result<(Session, f64), String> {
        let mut s = crate::session();
        s.execute("file.insert_step", &json!({"path": FILE})).map_err(|e| format!("insert: {e}"))?;
        let outside = volume_and_area(&s).1;
        // an internal error carries its reason's words too: it is told apart by its kind
        s.execute("solid.shell", &json!({"body": "ruled loft", "faces": [[0, 0, 30]], "thickness": format!("{t} mm"), "direction": "inside"}))
            .map_err(|e| if matches!(e, solidcraft_engine::EngineError::Internal(..)) { format!("internal error: {e}") } else { e.to_string() })?;
        Ok((s, outside))
    };
    // One closed sound body whose volume lies within the wall times the outside it lines.
    let judge = |t: f64, s: &Session, outside: f64, failures: &mut Vec<String>| {
        let st = s.model.state();
        if st.bodies.len() != 1 {
            failures.push(format!("{t} mm: {} bodies", st.bodies.len()));
            return;
        }
        let body = &st.bodies[0].body;
        if body.shell_count() != 1 {
            failures.push(format!("{t} mm: {} shells", body.shell_count()));
        }
        let invalid = body.validity();
        if !invalid.is_empty() {
            failures.push(format!("{t} mm: invalid: {invalid:?}"));
        }
        // The open face is the circle at y = 0; the walls line the rest of the outside.
        let lined = outside - std::f64::consts::PI * 25.0 * 25.0;
        let got = volume(s);
        if !(got < t * lined && got > 0.85 * t * lined) {
            failures.push(format!("{t} mm: volume {got}, want within 0.85 to 1 x {}", t * lined));
        }
    };
    let mut failures = Vec::new();
    for t in [1.0, 2.0, 2.5, 3.0, 3.5, 3.8, 4.0, 4.5, 5.0] {
        let (s, outside) = match shell(t) {
            Ok(done) => done,
            Err(e) => {
                // edges left wider than the B-rep allows are what the second try with mated
                // tangent edges is for: a refusal still naming them is that try not reached
                if e.contains("SmBrep::Test #59 ") || e.contains("SmBrep::Test #82 ") {
                    failures.push(format!("{t} mm: refused for edge or vertex tolerance (tests #59/#82)"));
                }
                failures.push(format!("{t} mm: refused: {e}"));
                continue;
            }
        };
        judge(t, &s, outside, &mut failures);
    }
    match shell(30.0) {
        Ok(_) => failures.push("30 mm: built, though the walls cannot fit".into()),
        Err(e) if e.starts_with("internal error: ") => failures.push(format!("30 mm: an internal error, not a refusal: {e}")),
        // the wall the refusal names must be a wall (finite, positive, thinner than 30 mm) and
        // build as every wall above does, not only be accepted; only a refusal that names no wall
        // is taken as a plain "too thick" (#34749 review)
        Err(e) => match e.rsplit_once("a wall of ").and_then(|(_, rest)| rest.strip_suffix(" mm builds")) {
            Some(named) => match named.parse::<f64>() {
                Ok(w) if w.is_finite() && w > 0.0 && w < 30.0 => match shell(w) {
                    Ok((s, outside)) => judge(w, &s, outside, &mut failures),
                    Err(again) => failures.push(format!("30 mm: the refusal names {w} mm, which is refused too: {again}")),
                },
                _ => failures.push(format!("30 mm: the refusal names a wall no shell can have: {e}")),
            },
            None if e.contains("too thick") => {}
            None => failures.push(format!("30 mm: refused, but not as too thick: {e}")),
        },
    }
    assert!(failures.is_empty(), "{} failures:\n{}", failures.len(), failures.join("\n"));
}

/// #21312: a loft from a 70 × 50 rectangle with 12 mm rounded corners on XY up to a 20 mm
/// circle 17.5 mm above, shelled outward, was refused ("how far its neighbours extend to meet
/// it has no certified bound"): its walls are B-spline nets tangent across the seams of the
/// rounded corners, and the bottom plane meets them on a knot line where their speed jumps.
/// Closed (its void sealed inside) and with the bottom open, at 1 and 3 mm it shells into one
/// valid body. The shell
/// holds at least the slab of normals over the faces that grow, their area times the wall (the
/// walls curve outward); and every point of the outward offset lies within `t / cos(φ / 2)` of
/// the loft, `φ` the largest turn of the normal across an edge (at the bottom rim, under 136°:
/// less than 3 t), so it lies inside the loft's box grown by 3 t on every side.
#[test]
fn an_outward_shell_of_a_loft_from_a_rounded_rectangle_to_a_circle_builds() {
    for (open, t) in [(false, 1.0), (false, 3.0), (true, 1.0), (true, 3.0)] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Bottom"}));
        run(&mut s, "sketch.rectangle.rounded", json!({"p0": [-35, -25], "p1": [35, 25], "radius": 12}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 17.5, "name": "Top"}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 20}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.loft", json!({"sections": [{"sketch": "Bottom"}, {"sketch": "Top"}], "body_name": "Body1"}));
        let (solid, area) = volume_and_area(&s);
        // the two points the shell's checks below classify: the loft's inside, which becomes the
        // shell's void, and a point over its top, inside the top's wall once it grows; the loft
        // itself holds the first and not the second, so an unchanged loft fails both
        let (void, wall) = (cad_values::Vec3::new(0.0, 0.0, 8.0), cad_values::Vec3::new(0.0, 0.0, 17.5 + t / 2.0));
        {
            let st = s.model.state();
            let loft = &st.bodies[0].body;
            assert_eq!(loft.classify_point(void).unwrap(), solidcraft_kernel::PointClass::Inside);
            assert_eq!(loft.classify_point(wall).unwrap(), solidcraft_kernel::PointClass::Outside);
        }
        let faces = if open { json!([[0, 0, 0]]) } else { json!([]) };
        run(&mut s, "solid.shell", json!({"body": "Body1", "faces": faces, "thickness": format!("{t} mm"), "direction": "outside"}));
        let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
        assert!(errors.is_empty(), "open {open}, {t} mm: {errors:?}");
        {
            let st = s.model.state();
            assert_eq!(st.bodies.len(), 1, "one body");
            let body = &st.bodies[0].body;
            // closed, the loft's void is sealed inside: an outer and an inner shell
            assert_eq!(body.shell_count(), if open { 1 } else { 2 }, "open {open}, {t} mm");
            assert!(body.validity().is_empty(), "{:?}", body.validity());
            // the loft's inside is the void, open at the bottom or sealed, and the top's wall
            // stands over the top face (#35649 review: with the bottom open, the counts and the
            // volume bounds alone also hold for the loft unchanged)
            assert_eq!(body.classify_point(void).unwrap(), solidcraft_kernel::PointClass::Outside, "open {open}, {t} mm: the void");
            assert_eq!(body.classify_point(wall).unwrap(), solidcraft_kernel::PointClass::Inside, "open {open}, {t} mm: the top's wall");
        }
        let (got, _) = volume_and_area(&s);
        // with the bottom open, the bottom (the rectangle less its corners' (4 - pi) 12²) grows no wall
        let grown = if open { area - (70.0 * 50.0 - (4.0 - std::f64::consts::PI) * 144.0) } else { area };
        let r = 3.0 * t;
        let most = (70.0 + 2.0 * r) * (50.0 + 2.0 * r) * (17.5 + 2.0 * r) - solid;
        assert!(got > grown * t && got < most, "open {open}, {t} mm: shell volume {got}, at least {} and less than {most}", grown * t);
    }
}

/// #35649: every outward and two-sided shell of the hard lofts the case generator makes that
/// this PR builds and main refused ("how far its neighbours extend to meet it has no certified
/// bound"), and every outward or two-sided shell of the same bodies main already built, each
/// checked for one sound body (shelled closed, an outer and an inner shell; opened, one shell)
/// with a volume bounded from the body's own geometry, not from a run (#35649 review):
///
/// - Both sides, the wall `t` centred on the surface: by Steiner's formula the volume between
///   the offsets at `±t/2` is `A t + (t³/12) ∫ K dA`, the mean-curvature terms cancelling, `A`
///   the area of the faces that grow. The Gaussian term is under `4π t³/12` per turn of the
///   normal, and the rims add or take wedges of at most `t²/2` per unit of rim length, so the
///   volume lies within 5 % of `A t` for these walls (at most 3 mm, rims under 400 mm).
/// - Outward: `A t + t² ∫ H dA + (t³/3) ∫ K dA` plus the rims' wedges. The issue's and the
///   leaning loft are convex (`H ≥ 0`), so the volume is at least `A t`; the waisted loft is a
///   saddle at its waist, whose concave radius is at least its smallest section's corner,
///   6 mm, so at least `A t (1 − t / 6)`. Every point of the outward offset lies within
///   `t / cos(φ / 2) < 3 t` of the body (`φ` under 136° at its rims, as in the test above), so
///   the shell lies inside the body's box grown by `3 t` on every side, less the body. The flat
///   loft's wall leans out by 29 mm over its 9 mm of height, 17.2° from its bottom, so there it
///   is `t / sin(17.2° / 2) < 7 t`.
///
/// The bodies: the issue's rounded rectangle to a circle, a waisted loft of three sections, and a
/// leaning ellipse to a circle; a hexagon, a square and a long flat rectangle to a circle; the
/// issue's loft with its circle off centre, tilted by 30°, and 600 mm away from the origin. They are
/// shelled closed, with the bottom open and with the top open,
/// at 0.5 to 3 mm (the four that take over 15 s in a release build stay in the local case runs).
/// A change to the reach of B-spline walls that refuses one of them again, or builds it into a
/// shape whose volume leaves these bounds, fails here and names the case. The cases run on
/// threads, as each is its own session.
#[test]
fn every_hard_loft_shell_this_pr_builds_keeps_building_with_its_volume() {
    let bodies: &[(&str, &str)] = &[
        (
            "issue",
            "[{\"command\": \"sketch.create\", \"params\": {\"plane\": {\"origin\": [0, 0, 0], \"x_dir\": [1, 0, 0], \"y_dir\": [0, 1, 0]}}}, {\"command\": \"sketch.rectangle.rounded\", \"params\": {\"p0\": [-35, -25], \"p1\": [35, 25], \"radius\": \"12\"}}, {\"command\": \"sketch.finish\", \"params\": {}}, {\"command\": \"sketch.create\", \"params\": {\"plane\": {\"origin\": [0, 0, 17.5], \"x_dir\": [1, 0, 0], \"y_dir\": [0, 1, 0]}}}, {\"command\": \"sketch.circle.center\", \"params\": {\"center\": [0, 0], \"radius\": \"20\"}}, {\"command\": \"sketch.finish\", \"params\": {}}, {\"command\": \"solid.loft\", \"params\": {\"sections\": [{\"sketch\": 1}, {\"sketch\": 2}]}}]",
        ),
        (
            "waist",
            "[{\"command\": \"sketch.create\", \"params\": {\"plane\": {\"origin\": [0, 0, 0], \"x_dir\": [1, 0, 0], \"y_dir\": [0, 1, 0]}}}, {\"command\": \"sketch.rectangle.rounded\", \"params\": {\"p0\": [-30, -20], \"p1\": [30, 20], \"radius\": \"8\"}}, {\"command\": \"sketch.finish\", \"params\": {}}, {\"command\": \"sketch.create\", \"params\": {\"plane\": {\"origin\": [0, 0, 20], \"x_dir\": [1, 0, 0], \"y_dir\": [0, 1, 0]}}}, {\"command\": \"sketch.circle.center\", \"params\": {\"center\": [0, 0], \"radius\": \"14\"}}, {\"command\": \"sketch.finish\", \"params\": {}}, {\"command\": \"sketch.create\", \"params\": {\"plane\": {\"origin\": [0, 0, 40], \"x_dir\": [1, 0, 0], \"y_dir\": [0, 1, 0]}}}, {\"command\": \"sketch.rectangle.rounded\", \"params\": {\"p0\": [-22, -22], \"p1\": [22, 22], \"radius\": \"6\"}}, {\"command\": \"sketch.finish\", \"params\": {}}, {\"command\": \"solid.loft\", \"params\": {\"sections\": [{\"sketch\": 1}, {\"sketch\": 2}, {\"sketch\": 3}]}}]",
        ),
        (
            "lean",
            "[{\"command\": \"sketch.create\", \"params\": {\"plane\": {\"origin\": [0, 0, 0], \"x_dir\": [1, 0, 0], \"y_dir\": [0, 1, 0]}}}, {\"command\": \"sketch.ellipse\", \"params\": {\"center\": [0, 0], \"major\": [30, 0], \"minor_radius\": 18}}, {\"command\": \"sketch.finish\", \"params\": {}}, {\"command\": \"sketch.create\", \"params\": {\"plane\": {\"origin\": [0, 0, 35], \"x_dir\": [1, 0, 0], \"y_dir\": [0, 1, 0]}}}, {\"command\": \"sketch.circle.center\", \"params\": {\"center\": [12, 6], \"radius\": \"10\"}}, {\"command\": \"sketch.finish\", \"params\": {}}, {\"command\": \"solid.loft\", \"params\": {\"sections\": [{\"sketch\": 1}, {\"sketch\": 2}]}}]",
        ),
        (
            "hex",
            "[{\"command\": \"sketch.create\", \"params\": {\"plane\": {\"origin\": [0, 0, 0], \"x_dir\": [1, 0, 0], \"y_dir\": [0, 1, 0]}}}, {\"command\": \"sketch.polygon.inscribed\", \"params\": {\"center\": [0, 0], \"radius\": 25, \"sides\": 6}}, {\"command\": \"sketch.finish\", \"params\": {}}, {\"command\": \"sketch.create\", \"params\": {\"plane\": {\"origin\": [0, 0, 30], \"x_dir\": [1, 0, 0], \"y_dir\": [0, 1, 0]}}}, {\"command\": \"sketch.circle.center\", \"params\": {\"center\": [0, 0], \"radius\": \"15\"}}, {\"command\": \"sketch.finish\", \"params\": {}}, {\"command\": \"solid.loft\", \"params\": {\"sections\": [{\"sketch\": 1}, {\"sketch\": 2}]}}]",
        ),
        (
            "square",
            "[{\"command\": \"sketch.create\", \"params\": {\"plane\": {\"origin\": [0, 0, 0], \"x_dir\": [1, 0, 0], \"y_dir\": [0, 1, 0]}}}, {\"command\": \"sketch.rectangle.rounded\", \"params\": {\"p0\": [-25.0, -25.0], \"p1\": [25.0, 25.0], \"radius\": \"5\"}}, {\"command\": \"sketch.finish\", \"params\": {}}, {\"command\": \"sketch.create\", \"params\": {\"plane\": {\"origin\": [0, 0, 25], \"x_dir\": [1, 0, 0], \"y_dir\": [0, 1, 0]}}}, {\"command\": \"sketch.circle.center\", \"params\": {\"center\": [0, 0], \"radius\": \"15\"}}, {\"command\": \"sketch.finish\", \"params\": {}}, {\"command\": \"solid.loft\", \"params\": {\"sections\": [{\"sketch\": 1}, {\"sketch\": 2}]}}]",
        ),
        (
            "flat",
            "[{\"command\": \"sketch.create\", \"params\": {\"plane\": {\"origin\": [0, 0, 0], \"x_dir\": [1, 0, 0], \"y_dir\": [0, 1, 0]}}}, {\"command\": \"sketch.rectangle.rounded\", \"params\": {\"p0\": [-45.0, -20.0], \"p1\": [45.0, 20.0], \"radius\": \"6\"}}, {\"command\": \"sketch.finish\", \"params\": {}}, {\"command\": \"sketch.create\", \"params\": {\"plane\": {\"origin\": [0, 0, 9], \"x_dir\": [1, 0, 0], \"y_dir\": [0, 1, 0]}}}, {\"command\": \"sketch.circle.center\", \"params\": {\"center\": [0, 0], \"radius\": \"16\"}}, {\"command\": \"sketch.finish\", \"params\": {}}, {\"command\": \"solid.loft\", \"params\": {\"sections\": [{\"sketch\": 1}, {\"sketch\": 2}]}}]",
        ),
        (
            "off",
            "[{\"command\": \"sketch.create\", \"params\": {\"plane\": {\"origin\": [0, 0, 0], \"x_dir\": [1, 0, 0], \"y_dir\": [0, 1, 0]}}}, {\"command\": \"sketch.rectangle.rounded\", \"params\": {\"p0\": [-35.0, -25.0], \"p1\": [35.0, 25.0], \"radius\": \"12\"}}, {\"command\": \"sketch.finish\", \"params\": {}}, {\"command\": \"sketch.create\", \"params\": {\"plane\": {\"origin\": [0, 0, 17.5], \"x_dir\": [1, 0, 0], \"y_dir\": [0, 1, 0]}}}, {\"command\": \"sketch.circle.center\", \"params\": {\"center\": [8, 5], \"radius\": \"18\"}}, {\"command\": \"sketch.finish\", \"params\": {}}, {\"command\": \"solid.loft\", \"params\": {\"sections\": [{\"sketch\": 1}, {\"sketch\": 2}]}}]",
        ),
        (
            "tilt",
            "[{\"command\": \"sketch.create\", \"params\": {\"plane\": {\"origin\": [0, 0, 0], \"x_dir\": [0.8660254037844387, 0, -0.49999999999999994], \"y_dir\": [0, 1, 0]}}}, {\"command\": \"sketch.rectangle.rounded\", \"params\": {\"p0\": [-35.0, -25.0], \"p1\": [35.0, 25.0], \"radius\": \"12\"}}, {\"command\": \"sketch.finish\", \"params\": {}}, {\"command\": \"sketch.create\", \"params\": {\"plane\": {\"origin\": [8.749999999999998, 0.0, 15.155444566227677], \"x_dir\": [0.8660254037844387, 0, -0.49999999999999994], \"y_dir\": [0, 1, 0]}}}, {\"command\": \"sketch.circle.center\", \"params\": {\"center\": [0, 0], \"radius\": \"20\"}}, {\"command\": \"sketch.finish\", \"params\": {}}, {\"command\": \"solid.loft\", \"params\": {\"sections\": [{\"sketch\": 1}, {\"sketch\": 2}]}}]",
        ),
        (
            "far",
            "[{\"command\": \"sketch.create\", \"params\": {\"plane\": {\"origin\": [500, -300, 200], \"x_dir\": [1, 0, 0], \"y_dir\": [0, 1, 0]}}}, {\"command\": \"sketch.rectangle.rounded\", \"params\": {\"p0\": [-35.0, -25.0], \"p1\": [35.0, 25.0], \"radius\": \"12\"}}, {\"command\": \"sketch.finish\", \"params\": {}}, {\"command\": \"sketch.create\", \"params\": {\"plane\": {\"origin\": [500, -300, 217.5], \"x_dir\": [1, 0, 0], \"y_dir\": [0, 1, 0]}}}, {\"command\": \"sketch.circle.center\", \"params\": {\"center\": [0, 0], \"radius\": \"20\"}}, {\"command\": \"sketch.finish\", \"params\": {}}, {\"command\": \"solid.loft\", \"params\": {\"sections\": [{\"sketch\": 1}, {\"sketch\": 2}]}}]",
        ),
    ];
    // (body, its box's sides in mm, the smallest radius its waist is concave at, the area in
    // mm² of its bottom and its top, the faces a shell opening them grows no wall on)
    let pi = std::f64::consts::PI;
    let geometry: &[(&str, [f64; 3], Option<f64>, f64, f64)] = &[
        ("issue", [70.0, 50.0, 17.5], None, 70.0 * 50.0 - (4.0 - pi) * 144.0, pi * 400.0),
        ("waist", [60.0, 40.0, 40.0], Some(6.0), 60.0 * 40.0 - (4.0 - pi) * 64.0, 44.0 * 44.0 - (4.0 - pi) * 36.0),
        ("lean", [60.0, 36.0, 35.0], None, pi * 30.0 * 18.0, pi * 100.0),
        // hexagon and square are shelled to both sides only: their boxes are not used
        ("hex", [50.0, 50.0, 30.0], None, 1.5 * 3f64.sqrt() * 625.0, pi * 225.0),
        ("square", [50.0, 50.0, 25.0], None, 50.0 * 50.0 - (4.0 - pi) * 25.0, pi * 225.0),
        ("flat", [90.0, 40.0, 9.0], None, 90.0 * 40.0 - (4.0 - pi) * 36.0, pi * 256.0),
        ("off", [70.0, 50.0, 17.5], None, 70.0 * 50.0 - (4.0 - pi) * 144.0, pi * 324.0),
        ("tilt", [70.0, 50.0, 40.0], None, 70.0 * 50.0 - (4.0 - pi) * 144.0, pi * 400.0),
        ("far", [70.0, 50.0, 17.5], None, 70.0 * 50.0 - (4.0 - pi) * 144.0, pi * 400.0),
    ];
    // (case, body, faces left open, direction, wall in mm, refused on main)
    let cases: &[(&str, &str, &str, &str, &str, bool)] = &[
        ("issue_bottom_outside_0.5", "issue", "[[0, 0, 0]]", "outside", "0.5", true),
        ("issue_bottom_outside_1", "issue", "[[0, 0, 0]]", "outside", "1", true),
        ("issue_bottom_outside_2", "issue", "[[0, 0, 0]]", "outside", "2", true),
        ("issue_bottom_outside_3", "issue", "[[0, 0, 0]]", "outside", "3", true),
        ("issue_closed_both_0.5", "issue", "[]", "both", "0.5", true),
        ("issue_closed_both_1", "issue", "[]", "both", "1", true),
        ("issue_closed_both_2", "issue", "[]", "both", "2", true),
        ("issue_closed_both_3", "issue", "[]", "both", "3", true),
        ("issue_closed_outside_0.5", "issue", "[]", "outside", "0.5", true),
        ("issue_closed_outside_1", "issue", "[]", "outside", "1", true),
        ("issue_closed_outside_2", "issue", "[]", "outside", "2", true),
        ("issue_closed_outside_3", "issue", "[]", "outside", "3", true),
        ("issue_bottom_both_2", "issue", "[[0, 0, 0]]", "both", "2", true),
        ("issue_bottom_both_3", "issue", "[[0, 0, 0]]", "both", "3", true),
        ("issue_top_both_0.5", "issue", "[[0, 0, 17.5]]", "both", "0.5", true),
        ("issue_top_both_1", "issue", "[[0, 0, 17.5]]", "both", "1", true),
        ("issue_top_both_2", "issue", "[[0, 0, 17.5]]", "both", "2", true),
        ("issue_top_both_3", "issue", "[[0, 0, 17.5]]", "both", "3", true),
        ("issue_top_outside_0.5", "issue", "[[0, 0, 17.5]]", "outside", "0.5", true),
        ("issue_top_outside_2", "issue", "[[0, 0, 17.5]]", "outside", "2", true),
        ("issue_top_outside_3", "issue", "[[0, 0, 17.5]]", "outside", "3", true),
        ("waist_bottom_outside_0.5", "waist", "[[0, 0, 0]]", "outside", "0.5", true),
        ("waist_closed_both_0.5", "waist", "[]", "both", "0.5", true),
        ("waist_closed_both_1", "waist", "[]", "both", "1", true),
        ("waist_closed_outside_0.5", "waist", "[]", "outside", "0.5", true),
        ("waist_bottom_both_0.5", "waist", "[[0, 0, 0]]", "both", "0.5", true),
        ("waist_bottom_both_1", "waist", "[[0, 0, 0]]", "both", "1", true),
        ("waist_top_both_0.5", "waist", "[[0, 0, 40]]", "both", "0.5", true),
        ("waist_top_both_1", "waist", "[[0, 0, 40]]", "both", "1", true),
        ("waist_top_outside_0.5", "waist", "[[0, 0, 40]]", "outside", "0.5", true),
        ("hex_top_both_1", "hex", "[[0, 0, 30]]", "both", "1", true),
        ("hex_top_both_3", "hex", "[[0, 0, 30]]", "both", "3", true),
        ("square_top_both_1", "square", "[[0, 0, 25]]", "both", "1", true),
        ("square_top_both_2.5", "square", "[[0, 0, 25]]", "both", "2.5", true),
        ("flat_top_both_1", "flat", "[[0, 0, 9]]", "both", "1", true),
        ("flat_top_outside_1", "flat", "[[0, 0, 9]]", "outside", "1", true),
        ("flat_closed_outside_1", "flat", "[]", "outside", "1", true),
        ("flat_bottom_outside_2.5", "flat", "[[0, 0, 0]]", "outside", "2.5", true),
        ("off_top_both_2.5", "off", "[[8, 5, 17.5]]", "both", "2.5", true),
        ("tilt_top_both_2.5", "tilt", "[[8.75, 0, 15.155444566227677]]", "both", "2.5", true),
        ("far_top_both_2.5", "far", "[[500, -300, 217.5]]", "both", "2.5", true),
        ("lean_bottom_both_0.5", "lean", "[[0, 0, 0]]", "both", "0.5", false),
        ("lean_bottom_both_1", "lean", "[[0, 0, 0]]", "both", "1", false),
        ("lean_bottom_both_2", "lean", "[[0, 0, 0]]", "both", "2", false),
        ("lean_bottom_both_3", "lean", "[[0, 0, 0]]", "both", "3", false),
        ("lean_bottom_outside_0.5", "lean", "[[0, 0, 0]]", "outside", "0.5", false),
        ("lean_bottom_outside_1", "lean", "[[0, 0, 0]]", "outside", "1", false),
        ("lean_bottom_outside_2", "lean", "[[0, 0, 0]]", "outside", "2", false),
        ("lean_bottom_outside_3", "lean", "[[0, 0, 0]]", "outside", "3", false),
        ("lean_closed_both_0.5", "lean", "[]", "both", "0.5", false),
        ("lean_closed_both_1", "lean", "[]", "both", "1", false),
        ("lean_closed_both_2", "lean", "[]", "both", "2", false),
        ("lean_closed_both_3", "lean", "[]", "both", "3", false),
        ("lean_closed_outside_0.5", "lean", "[]", "outside", "0.5", false),
        ("lean_closed_outside_1", "lean", "[]", "outside", "1", false),
        ("lean_closed_outside_2", "lean", "[]", "outside", "2", false),
        ("lean_closed_outside_3", "lean", "[]", "outside", "3", false),
        ("lean_top_both_0.5", "lean", "[[12, 6, 35]]", "both", "0.5", false),
        ("lean_top_both_1", "lean", "[[12, 6, 35]]", "both", "1", false),
        ("lean_top_both_2", "lean", "[[12, 6, 35]]", "both", "2", false),
        ("lean_top_both_3", "lean", "[[12, 6, 35]]", "both", "3", false),
        ("lean_top_outside_0.5", "lean", "[[12, 6, 35]]", "outside", "0.5", false),
        ("lean_top_outside_1", "lean", "[[12, 6, 35]]", "outside", "1", false),
        ("lean_top_outside_2", "lean", "[[12, 6, 35]]", "outside", "2", false),
        ("lean_top_outside_3", "lean", "[[12, 6, 35]]", "outside", "3", false),
    ];
    let shell = |&(name, body, faces, direction, t, _): &(&str, &str, &str, &str, &str, bool)| -> Result<(), String> {
        let (_, commands) = bodies.iter().find(|(b, _)| *b == body).ok_or("no body")?;
        let commands: Vec<serde_json::Value> = serde_json::from_str(commands).map_err(|e| e.to_string())?;
        let mut s = crate::session();
        for c in &commands {
            s.execute(c["command"].as_str().unwrap_or(""), &c["params"]).map_err(|e| format!("{name}: {c}: {e}"))?;
        }
        let faces: serde_json::Value = serde_json::from_str(faces).map_err(|e| e.to_string())?;
        let before = s.model.state().bodies.first().map(|b| solidcraft_kernel::measure(&b.body)).ok_or("no body")?.map_err(|e| e.to_string())?;
        // the middle of the solid, which the shell leaves empty: a body given back as it was has the
        // volume of some of the open outward shells, but not their hollow (#35649 review)
        let middle = |s: &Session| {
            let st = s.model.state();
            let b = &st.bodies.first().ok_or("no body")?.body;
            Ok::<_, String>((b.exact_bounds().map_err(|e| e.to_string())?.center(), b.clone()))
        };
        let (inside, solid) = middle(&s)?;
        let is_at = |b: &solidcraft_kernel::Body| b.classify_point(inside).map_err(|e| e.to_string());
        if is_at(&solid)? != solidcraft_kernel::PointClass::Inside {
            return Err(format!("{name}: {inside:?} is not inside the loft"));
        }
        let shell = json!({"body": "Body1", "faces": faces, "thickness": format!("{t} mm"), "direction": direction});
        s.execute("solid.shell", &shell).map_err(|e| format!("{name}: refused: {e}"))?;
        let st = s.model.state();
        let [b] = st.bodies.as_slice() else {
            return Err(format!("{name}: {} bodies", st.bodies.len()));
        };
        // shelled closed, the body keeps its inside as a void: an outer and an inner shell
        let shells = if faces.as_array().is_some_and(Vec::is_empty) { 2 } else { 1 };
        if b.body.shell_count() != shells || !b.body.validity().is_empty() {
            return Err(format!("{name}: {} shells, {:?}", b.body.shell_count(), b.body.validity()));
        }
        if is_at(&b.body)? != solidcraft_kernel::PointClass::Outside {
            return Err(format!("{name}: no hollow at {inside:?}"));
        }
        let got = solidcraft_kernel::measure(&b.body).map_err(|e| e.to_string())?.volume;
        let &(_, [l, w, h], concave, bottom, top) = geometry.iter().find(|g| g.0 == body).ok_or("no geometry")?;
        let t: f64 = t.parse().map_err(|_| "wall")?;
        // the faces that grow: every face but those left open
        let open = if name.contains("_bottom_") {
            bottom
        } else if name.contains("_top_") {
            top
        } else {
            0.0
        };
        let a = before.area - open;
        let (low, high) = if direction == "both" {
            (0.95 * a * t, 1.05 * a * t)
        } else {
            let r = if body == "flat" { 7.0 } else { 3.0 } * t;
            let low = concave.map_or(a * t, |c| a * t * (1.0 - t / c));
            (low, (l + 2.0 * r) * (w + 2.0 * r) * (h + 2.0 * r) - before.volume)
        };
        if !(got > low && got < high) {
            return Err(format!("{name}: volume {got}, outside ({low}, {high}) from the body's area {a} and wall {t}"));
        }
        Ok(())
    };
    let failures: Vec<String> = on_workers(cases, shell).into_iter().filter_map(Result::err).collect();
    assert!(failures.is_empty(), "{} of {} shells: {failures:#?}", failures.len(), cases.len());
}

/// #21312: the issue's loft as a tube, its bottom and its top both left open and its wall 2 mm
/// about the surface, and what is built on it afterwards. Each side wall is there twice, under its own
/// name on the outside and as the shell's `inner` one inside, and the two ends keep the names of
/// the faces that were left open: a later feature that names one finds it. A hole drilled across
/// passes through the wall twice, and a new wall thickness rebuilds the shell and the hole. The
/// volumes are the walls' area times the thickness (within 5 %, as in the test above).
///
/// Refused before: the inner wall was made by pushing the open ends out past the opening, which
/// walls that meet in a tangent at the circle do not allow.
#[test]
fn a_two_sided_tube_of_a_loft_keeps_its_names_and_takes_a_hole_and_a_new_wall() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Bottom"}));
    run(&mut s, "sketch.rectangle.rounded", json!({"p0": [-35, -25], "p1": [35, 25], "radius": 12}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 17.5, "name": "Top"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 20}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": "Bottom"}, {"sketch": "Top"}], "body_name": "Body1"}));
    let names = |s: &mut Session| -> std::collections::BTreeSet<String> {
        let faces = s.execute("model.faces", &json!({"body": "Body1"})).unwrap();
        faces["faces"].as_array().unwrap().iter().map(|f| f["name"].as_str().unwrap().to_string()).collect()
    };
    let before = names(&mut s);
    let ends: Vec<&String> = before.iter().filter(|n| n.ends_with(":start") || n.ends_with(":end")).collect();
    assert_eq!((before.len(), ends.len()), (10, 2), "{before:?}");
    let pi = std::f64::consts::PI;
    let walls = volume_and_area(&s).1 - (70.0 * 50.0 - (4.0 - pi) * 144.0) - pi * 400.0;
    run(
        &mut s,
        "solid.shell",
        json!({"body": "Body1", "faces": [[0, 0, 0], [0, 0, 17.5]], "thickness": "2 mm", "direction": "both", "name": "Tube"}),
    );
    let judge = |s: &Session, t: f64, holed: bool| {
        let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
        assert!(errors.is_empty(), "{t} mm, hole {holed}: {errors:?}");
        let st = s.model.state();
        assert_eq!(st.bodies.len(), 1, "{t} mm, hole {holed}");
        let body = &st.bodies[0].body;
        assert_eq!(body.shell_count(), 1, "{t} mm, hole {holed}");
        assert!(body.validity().is_empty(), "{t} mm, hole {holed}: {:?}", body.validity());
        // open from end to end, and open to the side along the hole
        for z in [0.1, 8.0, 17.4] {
            let at = body.classify_point(cad_values::Vec3::new(0.0, 0.0, z)).unwrap();
            assert_eq!(at, solidcraft_kernel::PointClass::Outside, "{t} mm, hole {holed}: the axis at {z}");
        }
        // along the hole's own axis a ray meets both skins of both walls, and nothing once it is cut
        let hits = body.face_hits_by_ray([-100.0, 0.0, 8.0], [1.0, 0.0, 0.0]).unwrap().len();
        assert_eq!(hits, if holed { 0 } else { 4 }, "{t} mm, hole {holed}: faces along the hole's axis");
        let (got, a) = volume_and_area(s);
        // the hole takes a disc of 3 mm radius out of each of the two walls it passes, longer
        // the more they lean; they lean by under 60°, so at most twice that
        let disc = 2.0 * pi * 9.0 * t;
        let (low, high) = if holed { (0.95 * walls * t - 2.0 * disc, 1.05 * walls * t - disc) } else { (0.95 * walls * t, 1.05 * walls * t) };
        assert!(got > low && got < high, "{t} mm, hole {holed}: volume {got}, area {a}, outside ({low}, {high})");
        got
    };
    let whole = judge(&s, 2.0, false);
    // The shell's own feature id, off one of its walls' names, then every name derived from it.
    let after = names(&mut s);
    let shell = after.iter().find_map(|n| n.split_once(":inner(")).map(|(id, _)| id.to_string()).expect("an inner wall");
    let mut want = before.clone();
    want.extend(before.iter().filter(|n| !ends.contains(n)).map(|n| format!("{shell}:inner({n})")));
    assert_eq!(after, want);
    run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 200, "base": [-100, 0, 8], "axis": "X", "operation": "cut"}));
    let holed = judge(&s, 2.0, true);
    assert!(holed < whole, "{holed} of {whole}");
    for t in [1.0, 3.0, 2.0] {
        run(&mut s, "timeline.edit", json!({"feature": "Tube", "set": {"thickness": format!("{t} mm")}}));
        let again = judge(&s, t, true);
        assert!(t != 2.0 || (again - holed).abs() < 1e-6 * holed, "back at 2 mm: {again}, before {holed}");
    }
}

/// #34749, found by @bherbruck: the four corners of #20595's lofted body shell alike. The body is
/// the same on both sides of x = 0 and of z = 30, so the four quarters of its shell hold the same
/// volume, whatever the right volume is. At these four walls the offsets of a corner and of the
/// flat face beside it cross in several curves that leave one point near the open end, and the
/// short stem below goes with any one of them. The mate took the curve that had the stem: at one
/// or two corners the wrong one, up to 4.6 mm from the edge's offset, and the shell came out 1.9 to
/// 25 mm^3 too large with nothing said.
///
/// Equal quarters alone would also hold if all four corners went wrong alike, so the whole is
/// checked too, against a volume worked out without the kernel ([`quarters_are_alike`]).
#[test]
fn the_four_corners_of_a_lofted_shell_are_alike() {
    let walls = [(3.45, 55_393.251), (3.55, 56_832.865), (3.75, 59_684.919), (4.9, 75_389.905)];
    quarters_are_alike(&walls.map(|(t, whole)| (ROUND_END, t, whole)));
}

/// #34749: two walls of that shell can meet at a thousandth of a radian, and the edge between them
/// then steps sideways by a few micrometres where the error of the two offsets crosses it. The
/// step is within the edge's tolerance, but it turns on too small a radius for SMLib's check, which
/// refused these walls: 4.05 and 4.3 mm with the round end open, five with both ends open. The
/// kernel bridges the step (`heal_trim_cusps`).
#[test]
fn a_lofted_shell_whose_edge_steps_sideways_builds() {
    let round = [(4.05, 63_895.417), (4.3, 67_342.617)];
    let both = [(3.8, 53_471.042), (4.05, 56_725.056), (4.15, 58_017.544), (4.2, 58_661.833), (4.35, 60_586.888)];
    let round = round.map(|(t, whole)| (ROUND_END, t, whole));
    quarters_are_alike(&[&round[..], &both.map(|(t, whole)| (BOTH_ENDS, t, whole))].concat());
}

/// #35649: a wall of that shell which the usual way refuses and a later one builds, its quarters alike.
/// The usual way made once more with its edges as traced builds this wall too, but tried before
/// that later way it left the quarters 10.6 mm^3 apart: 18198.222 and 18187.612 instead of
/// 18185.635 four times.
#[test]
fn a_later_way_that_builds_a_lofted_shell_keeps_its_corners_alike() {
    let shells: &[(&[[i32; 3]], f64, f64)] = &[(ROUND_END, 4.7, 72_742.722)];
    quarters_are_alike(shells);
    // As the app and the CLI make it: a fast run first, which has not that later way.
    solidcraft_kernel::rigor::following_designs(|| quarters_are_alike(shells));
}

/// A point of each face the dome of #25995 is opened at: its wide end, its narrow end, its bottom.
const WIDE_END: [f64; 3] = [182.0, 0.0, -7.87];
const NARROW_END: [f64; 3] = [0.0, 0.0, -8.3];
const BOTTOM: [f64; 3] = [168.27, 8.17, -20.0];

/// #34749: the dome of #25995, hollowed. The dome is a loft through 15 arches, each a cosine from
/// its ridge down to a straight foot 3 mm high. `main` refuses these walls: 2 and 2.9 mm with the
/// wide end open, 1 mm with the narrow end open, and 2.999 and 4 mm with the bottom open. The last
/// two stand for one branch of an intersection traced twice, which was taken for two.
///
/// From 2.999 mm up with an end open the inset of the foot closes along a part of its length:
/// [`the_dome_of_25995_shells_at_every_wall`].
///
/// The shells run as they do in the app for a design with "Certify geometry" off, the setting of a
/// new design. With it on the offset of the dome's roof is not proved within its bound, at any of
/// these walls and at thinner ones, and the shell is refused (on `main` as well).
#[test]
fn the_dome_of_25995_shells() {
    solidcraft_kernel::rigor::following_designs(|| {
        shell_the_dome(&[
            (WIDE_END, 2.0, 81_123.140, 15),
            (WIDE_END, 2.9, 115_475.059, 15),
            (NARROW_END, 1.0, 42_082.184, 15),
            (BOTTOM, 2.999, 82_459.756, 15),
            (BOTTOM, 4.0, 107_989.483, 15),
        ]);
    });
}

/// #39522: the dome of [`the_dome_of_25995_shells`] with an end open, at walls about as thick as its
/// foot is high. On the inset of that low strip the wall takes 3 mm at the bottom and less at the
/// curved side, which leans: about a 3 mm wall the inset closes along one part of the strip and
/// stays open along the rest, and its loop crossed itself where the two parts meet. From 2.999 mm up
/// every wall was refused. The strip is now split where its inset closes (`closing_strips`), and the
/// closed part gets no face.
///
/// The walls stand for the measures behind that, each of which fails without its own: the split
/// and its corner (3.5 mm, both ends), a closed part that ends in a sliver (2.999 mm, narrow end),
/// one branch traced twice (2.9999 mm, wide end).
///
/// With the wide end open the strip closes from both its ends as the wall grows, and is open in the
/// middle alone from 3.4 mm to about 3.65: a lens on each side, 0.23 mm high at 3.4 mm. The shell has
/// 15 faces with the two and 13 without (3.75 mm). Leaving them out filled a corner of 0.2 by 0.1 mm
/// along the foot, 1.18 mm^3 at 3.4 mm and 0.39 at 3.5 mm: too thick, which no check of the wall tells
/// (#39522), so the faces are counted.
///
/// Each volume was checked against the area of the inner walls: from one wall to the next it grows
/// by that area times the step, to 0.3 mm^3 over a step of 0.25 mm.
#[test]
fn the_dome_of_25995_shells_at_every_wall() {
    solidcraft_kernel::rigor::following_designs(|| {
        shell_the_dome(&[
            (WIDE_END, 2.9999, 119_206.575, 15),
            (WIDE_END, 3.5, 137_643.329, 15),
            (WIDE_END, 3.75, 146_710.083, 13),
            (NARROW_END, 2.999, 120_940.448, 15),
            (NARROW_END, 3.5, 139_618.578, 15),
        ]);
    });
}

/// Builds the dome of #25995 and shells it once for each of `walls`: the face it is opened at, the
/// wall in mm, and the volume and the number of faces of the shell.
fn shell_the_dome(walls: &[([f64; 3], f64, f64, usize)]) {
    // each arch's half width, foot, ridge and half width at the bottom, 13 mm apart
    const ARCHES: [[f64; 4]; 15] = [
        [19.0, -1.0, 5.0, 19.0],
        [27.0, 0.0, 9.0, 26.0],
        [34.0, 0.0, 13.0, 31.0],
        [41.0, 1.0, 16.0, 37.0],
        [47.0, 1.0, 19.0, 42.0],
        [51.0, 2.0, 21.0, 45.0],
        [54.0, 2.0, 22.0, 47.0],
        [56.0, 2.0, 23.0, 49.0],
        [57.0, 2.0, 23.0, 50.0],
        [56.0, 2.0, 22.0, 49.0],
        [54.0, 1.0, 21.0, 47.0],
        [50.0, 1.0, 18.0, 44.0],
        [46.0, 0.0, 16.0, 41.0],
        [40.0, 0.0, 12.0, 36.0],
        [33.0, -1.0, 9.0, 30.0],
    ];
    let rounded = |x: f64| (x * 1e4 + 0.5).floor() / 1e4;
    let mut s = crate::session();
    for (i, [half, foot, ridge, bottom]) in ARCHES.into_iter().enumerate() {
        let arch: Vec<[f64; 2]> = (0..=40)
            .map(|j| {
                let y = half - f64::from(j) * half / 20.0;
                let up = (ridge - foot) * (std::f64::consts::FRAC_PI_2 * y / half).det_cos();
                [rounded(y), rounded(foot + up)]
            })
            .collect();
        let base = json!([arch[40], [-bottom, -17], [-bottom, -20], [bottom, -20], [bottom, -17], arch[0]]);
        run(&mut s, "sketch.create", json!({"plane": "YZ", "offset": 13 * i, "name": format!("S{i}")}));
        run(&mut s, "sketch.spline.fit_point", json!({"points": arch}));
        run(&mut s, "sketch.line", json!({"points": base}));
        run(&mut s, "sketch.finish", json!({}));
    }
    let sections: Vec<_> = (0..ARCHES.len()).map(|i| json!({"sketch": format!("S{i}")})).collect();
    run(&mut s, "solid.loft", json!({"sections": sections, "body_name": "Dome"}));
    let whole = volume(&s);
    assert!((whole - 512_638.887).abs() < 0.001, "the dome holds {whole}");
    let mut failures = Vec::new();
    for &(open, t, want, faces) in walls {
        let shell = json!({"body": "Dome", "faces": [open], "thickness": format!("{t} mm"), "direction": "inside", "tangent_chain": true});
        if let Err(e) = s.execute("solid.shell", &shell) {
            failures.push(format!("{t} mm open at {open:?}: refused: {e}"));
            continue;
        }
        sound(&s);
        let got = volume(&s);
        // (a volume that cannot be measured is not a number, and is no match)
        let same = (got - want).abs() <= 0.01;
        if !same {
            failures.push(format!("{t} mm open at {open:?}: {got:.3} mm^3, want {want:.3}"));
        }
        let made = s.model.state().bodies[0].body.face_count();
        if made != faces {
            failures.push(format!("{t} mm open at {open:?}: {made} faces, want {faces}"));
        }
        run(&mut s, "edit.undo", json!({}));
    }
    assert!(failures.is_empty(), "{} failures:\n{}", failures.len(), failures.join("\n"));
}

/// #39522: a foot 3 mm high under a cone that leans out by 45 degrees, its cylinder of radius 20 parted
/// in two halves, hollowed from the top. The hollow's floor is the wall `t` above the bottom, and its
/// cylinder, of radius `20 - t`, goes on up to the cone's inset, at `3 + t tan(22.5)`: the foot has a
/// face in the hollow up to `t = 3 / (1 - tan(22.5)) = 5.121` mm. Each half was taken for the last piece
/// of a round inside the bottom's wall (#38694), as all of it is within 3 mm of the bottom, and left
/// out from 3 mm on. The cone then ran down to the floor, and the wall was too thick there without a word:
/// 21.39 mm^3 at 4 mm. The volumes are worked out by hand, and the last wall is past the limit.
#[test]
fn a_parted_foot_under_a_wall_that_leans_out_keeps_its_inset() {
    let pi = std::f64::consts::PI;
    let (radius, foot, high) = (20.0, 3.0, 20.0);
    let frustum = |a: f64, b: f64, h: f64| pi * h * (a * a + a * b + b * b) / 3.0;
    let solid = pi * radius * radius * foot + frustum(radius, radius + high, high);
    let mut failures = Vec::new();
    // the wall, whether the top is closed, and how many faces the shell has
    for (t, closed, faces) in [(4.0, false, 9), (4.0, true, 10), (5.1, false, 9), (5.13, false, 7), (5.2, false, 7), (6.0, false, 7)] {
        let case = format!("{t} mm, {}", if closed { "closed" } else { "open at the top" });
        let mut s = crate::session();
        for (z, name) in [(0.0, "Foot"), (foot, "Up")] {
            run(&mut s, "sketch.create", json!({"plane": "XY", "offset": z, "name": name}));
            run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": radius}));
            run(&mut s, "sketch.finish", json!({}));
        }
        run(&mut s, "solid.extrude", json!({"sketch": "Foot", "distance": foot, "body_name": "Cup"}));
        run(&mut s, "solid.extrude", json!({"sketch": "Up", "distance": high, "taper": "45 deg", "operation": "join"}));
        run(&mut s, "solid.split_face", json!({"faces": [[0, radius, 1.5]], "plane": {"origin": [0, 0, 0], "normal": [0, 1, 0]}}));
        let halves = s.model.state().bodies[0].body.face_count();
        assert_eq!(halves, 5, "the bottom, two halves of the foot, the cone and the top");
        let top = foot + high;
        let open = if closed { json!([]) } else { json!([[0, 0, top]]) };
        if let Err(e) = s.execute("solid.shell", &json!({"faces": open, "thickness": t, "direction": "inside"})) {
            failures.push(format!("{case}: refused: {e}"));
            continue;
        }
        // the cone's inset has the radius `z + lean` at `z`; it meets the foot's at `corner`, or the floor
        let lean = radius - foot - t * 2.0_f64.sqrt();
        let corner = (radius - t - lean).max(t);
        let lid = if closed { top - t } else { top };
        let hollow = pi * (radius - t) * (radius - t) * (corner - t) + frustum(corner + lean, lid + lean, lid - corner);
        let (got, want) = (volume(&s), solid - hollow);
        // (a volume that cannot be measured is not a number, and is no match)
        let same = (got - want).abs() <= 1e-4;
        if !same {
            failures.push(format!("{case}: {got} mm^3, want {want}"));
        }
        let st = s.model.state();
        let body = &st.bodies[0].body;
        if body.face_count() != faces || !body.validity().is_empty() {
            failures.push(format!("{case}: {} faces, want {faces}; {:?}", body.face_count(), body.validity()));
        }
    }
    assert!(failures.is_empty(), "{} failures:\n{}", failures.len(), failures.join("\n"));
}

/// #39522: thin walls of a block with a spline side, whose top edge there has a round that varies,
/// found in its review: the round's last piece, a hundredth of a millimetre long, was carried on past
/// the end of its curve ("parameter outside the natural domain"), and every wall from 0.288 to 0.48 mm
/// was refused, though they built before.
///
/// Worked out without a volume of the kernel to compare with: moved in by `t`, a solid with the same
/// faces and corners loses `A t - H t^2 + K t^3`, with `A` its area. So the volume over the wall is a
/// parabola in `t`, and the one through these three walls reaches the block's own area at `t = 0`.
#[test]
fn thin_walls_of_a_block_with_a_varying_round_along_a_spline_build() {
    let block = || {
        let mut s = crate::session();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Foot"}));
        run(&mut s, "sketch.line", json!({"points": [[40, 0], [0, -42.75653], [0, 0]]}));
        run(&mut s, "sketch.spline.fit_point", json!({"points": [[40, 0], [26.66667, 1.51873], [13.33333, 1.07918], [0, 0]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Foot", "distance": 17.16287}));
        run(
            &mut s,
            "solid.fillet",
            json!({"edges": [[26.66667, 1.51873, 17.16287]], "type": "variable", "smooth": false, "radius": 7.35336,
                "start": [40, 0, 17.16287], "mid": [[0.5, 1.03516]], "radius2": 5.27402}),
        );
        s
    };
    let area = volume_and_area(&block()).1;
    let [a, b, c] = [0.3, 0.4, 0.48];
    let [at_a, at_b, at_c] = [a, b, c].map(|t| {
        let mut s = block();
        run(&mut s, "solid.shell", json!({"faces": [], "thickness": t}));
        let st = s.model.state();
        let body = &st.bodies[0].body;
        assert_eq!((body.shell_count(), body.face_count()), (2, 16), "{t} mm: the outside and the hollow, eight faces each");
        assert!(body.validity().is_empty(), "{t} mm: {:?}", body.validity());
        volume(&s) / t
    });
    let first = (at_b - at_a) / (b - a);
    let second = ((at_c - at_b) / (c - b) - first) / (c - a);
    let reached = at_a - a * first + a * b * second;
    assert!((reached - area).abs() < 1e-5 * area, "the walls reach an area of {reached}, the block has {area}");
}

/// What the prism of [`a_prism_with_a_widening_chamfer_on_a_flat_net_keeps_its_wall`] holds inside
/// its planes moved in by `t`: the triangle `x, y >= t`, `x + y <= 60 - t sqrt(2)` (60 where the
/// `side` is open), from the bottom `z = tilt u / 60`, moved in, up to `lid`, less the chamfer
/// `u < 2 + z / 20` (`gain` 0.05) or `u < 4 - z / 20` (-0.05), moved in. All of it depends on
/// `u = x + y` alone, and between `u` and `u + du` lie `(u - 2 t) du` of the triangle: a cubic
/// between the breaks, which Simpson's rule takes exactly.
fn chamfered_prism(t: f64, tilt: f64, gain: f64, lid: f64, side: bool) -> f64 {
    let far = if side { 60.0 } else { 60.0 - t * 2.0_f64.sqrt() };
    let (slope, up) = (tilt / 60.0, t * (1.0 + 2.0 * (tilt / 60.0) * (tilt / 60.0)).sqrt());
    let foot = if gain > 0.0 { 2.0 } else { 4.0 } + t * (2.0 + gain * gain).sqrt();
    let height = |u: f64| {
        let (floor, cut) = (slope * u + up, (u - foot) / gain);
        let (from, to) = if gain > 0.0 { (floor, lid.min(cut)) } else { (floor.max(cut), lid) };
        (to - from).max(0.0) * (u - 2.0 * t)
    };
    // where the chamfer meets the lid, and the bottom
    let mut breaks = vec![2.0 * t, foot + gain * lid, (foot + gain * up) / (1.0 - gain * slope), far];
    breaks.retain(|u| (2.0 * t..=far).contains(u));
    breaks.sort_by(f64::total_cmp);
    breaks.windows(2).map(|w| (w[1] - w[0]) / 6.0 * (height(w[0]) + 4.0 * height(0.5 * (w[0] + w[1])) + height(w[1]))).sum()
}

/// #39522, beside #37932: a prism 40 tall on the triangle (0, 0), (60, 0), (0, 60), its upright
/// corner at (0, 0) cut off by a plane that leans by 1 in 20, shelled at 5 mm. The inset of that
/// chamfer closes along a part of its length, 18.5 mm from its narrow end, and the prism's ends
/// are faces of four edges between the same two walls, so the edge between the chamfer and the end
/// closes in both. Closed, the shell was refused for it: "an edge of the wall closes to nothing".
/// Open at the top or at the far side it was built, without the split.
///
/// The bottom has a freeform net of two by two points drawn to a point, at the cut corner or away
/// from it, and is flat: raised by 1e-7, or by `(x + y) / 60`. It has to give the wall a plane
/// gives: the volume is that of the planes ([`chamfered_prism`]), and a point 1 mm above the
/// cavity's floor is 1 mm from the body beside each corner of the triangle, so the wall under it is
/// 5 mm thick there.
#[test]
fn a_prism_with_a_widening_chamfer_on_a_flat_net_keeps_its_wall() {
    let (wall, half) = (5.0, 0.5_f64.sqrt());
    let nets = [([[0, 0], [60, 0], [0, 60]], [1, 1], 1e-7), ([[0, 0], [60, 0], [0, 60]], [1, 1], 1.0), ([[60, 0], [0, 0], [0, 60]], [0, 0], 1e-7)];
    let mut failures = Vec::new();
    for (corners, at, tilt) in nets {
        for gain in [0.05, -0.05] {
            for (open, faces) in [("nowhere", json!([])), ("at the top", json!([[20, 20, 40]])), ("at the side", json!([[30, 30, 20]]))] {
                let case = format!("net from {:?}, raised by {tilt}, chamfer {gain}, open {open}", corners[0]);
                let mut s = crate::session();
                run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
                run(&mut s, "sketch.line", json!({"points": corners, "closed": true}));
                run(&mut s, "sketch.finish", json!({}));
                run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 40, "body_name": "P"}));
                // the net's corners that are not at (0, 0)
                let moved = if at == [1, 1] { vec![[1, 0], [1, 1]] } else { vec![[0, 0], [0, 1], [1, 1]] };
                let moves: Vec<_> = moved.into_iter().map(|at| json!({"at": at, "by": [0, 0, tilt]})).collect();
                run(&mut s, "surface.edit_face", json!({"face": [20, 20, 0], "body": "P", "moves": moves, "freeform": true}));
                let cut = |z: f64| (if gain > 0.0 { 2.0 } else { 4.0 } + gain * z) * half;
                run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [half, half, 0], "y_dir": [0, 0, 1]}, "name": "C"}));
                run(&mut s, "sketch.line", json!({"points": [[cut(-5.0), -5], [cut(45.0), 45], [-10, 45], [-10, -5]], "closed": true}));
                run(&mut s, "sketch.finish", json!({}));
                run(&mut s, "solid.extrude", json!({"sketch": "C", "distance": 40, "direction": "symmetric", "operation": "cut", "targets": ["P"]}));
                if let Err(e) = s.execute("solid.shell", &json!({"body": "P", "faces": faces, "thickness": wall, "direction": "inside"})) {
                    failures.push(format!("{case}: refused: {e}"));
                    continue;
                }
                let lid = if open == "at the top" { 40.0 } else { 40.0 - wall };
                let want = chamfered_prism(0.0, tilt, gain, 40.0, false) - chamfered_prism(wall, tilt, gain, lid, open == "at the side");
                let got = volume(&s);
                if !((got - want).abs() < 1e-4) {
                    failures.push(format!("{case}: {got} mm^3, want {want}"));
                }
                let (faces, wanted) = (s.model.state().bodies[0].body.face_count(), if open == "nowhere" { 12 } else { 11 });
                if faces != wanted {
                    failures.push(format!("{case}: {faces} faces, want {wanted}"));
                }
                // 1 mm above the floor, over a point of the bottom beside each corner of the hollow
                let slope = tilt / 60.0;
                let up = (wall + 1.0) / (1.0 + 2.0 * slope * slope).sqrt();
                let above = |[x, y]: [f64; 2]| [x - slope * up, y - slope * up, slope * (x + y) + up];
                let points = [[6.5, 6.5], [44.5, 6.5], [6.5, 44.5]].map(above);
                let told = s.execute("inspect.distance_to_body", &json!({"body": "P", "points": points})).unwrap();
                for (i, point) in points.iter().enumerate() {
                    let off = told["results"][i]["distance_mm"].as_f64().unwrap();
                    if !((off - 1.0).abs() < 1e-6) {
                        failures.push(format!("{case}: {off} mm from the wall at {point:?}, want 1"));
                    }
                }
            }
        }
    }
    assert!(failures.is_empty(), "{} failures:\n{}", failures.len(), failures.join("\n"));
}

/// The end faces of #20595's loft that a shell opens.
const ROUND_END: &[[i32; 3]] = &[[0, 0, 30]];
const BOTH_ENDS: &[[i32; 3]] = &[[0, 0, 30], [0, 80, 30]];

/// Shells #20595's loft open at each of the ends to each wall (mm), cuts the shell at x = 0 and at
/// z = 30, and holds the four quarters to one volume (0.01 mm^3) and to the whole (0.3 mm^3).
///
/// The whole is worked out without the kernel, from the control points of the file's ten walls: at each
/// height every wall is moved by the thickness along its own normal, the cavity's section is what lies
/// inside all of those curves, two that part at a hollow crease run on to where they meet, and its
/// area is integrated over the height (Gauss, converged to 0.001 mm^3). The kernel's walls are nets
/// fitted to those offsets within the body's 1e-5 mm, which over 15 000 to 21 000 mm^2 is up to
/// 0.21 mm^3; the shells come out 0.06 to 0.21 mm^3 below. A corner gone wrong was 1.9 mm^3 or more.
fn quarters_are_alike(shells: &[(&[[i32; 3]], f64, f64)]) {
    const FILE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/step-regressions/shell_ruled_loft_circle_to_slot.step");
    let mut failures = Vec::new();
    for &(open, t, whole) in shells {
        let case = format!("{t} mm, {} open", if open.len() == 1 { "round end" } else { "both ends" });
        let mut s = crate::session();
        run(&mut s, "file.insert_step", json!({"path": FILE}));
        let shell = json!({"body": "ruled loft", "faces": open, "thickness": format!("{t} mm"), "direction": "inside"});
        if let Err(e) = s.execute("solid.shell", &shell) {
            failures.push(format!("{case}: refused: {e}"));
            continue;
        }
        run(&mut s, "solid.split_body", json!({"body": "ruled loft", "plane": "YZ"}));
        let halves: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
        for half in &halves {
            run(&mut s, "solid.split_body", json!({"body": half, "plane": {"origin": [0, 0, 30], "normal": [0, 0, 1]}}));
        }
        let quarters: Vec<f64> = s.model.state().bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).collect();
        if halves.len() != 2 || quarters.len() != 4 {
            failures.push(format!("{case}: {} halves, {} quarters", halves.len(), quarters.len()));
            continue;
        }
        // (`min` and `max` pass over a volume that is no number, and a comparison with one is false)
        if !quarters.iter().all(|v| v.is_finite()) {
            failures.push(format!("{case}: a quarter without a volume: {quarters:?}"));
            continue;
        }
        let (least, most) = quarters.iter().fold((f64::INFINITY, 0.0_f64), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
        if most - least > 0.01 {
            failures.push(format!("{case}: the quarters differ by {:.3} mm^3: {quarters:.3?}", most - least));
        }
        let got: f64 = quarters.iter().sum();
        if (got - whole).abs() > 0.3 {
            failures.push(format!("{case}: {got:.3} mm^3 in all, want {whole:.3}"));
        }
    }
    assert!(failures.is_empty(), "{} failures:\n{}", failures.len(), failures.join("\n"));
}

/// `run` of each of `items`, several beside each other: as many as the test runner gives this program
/// (`RUST_TEST_THREADS`, which `cargo xtask test` sets to its share of the machine), or one for each
/// core.
fn on_workers<T: Sync, R: Send>(items: &[T], run: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let given = std::env::var("RUST_TEST_THREADS").ok().and_then(|n| n.parse().ok());
    let workers = given.unwrap_or_else(|| std::thread::available_parallelism().map_or(1, usize::from));
    let next = std::sync::atomic::AtomicUsize::new(0);
    let work = || {
        let taken = std::iter::from_fn(|| items.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        taken.map(&run).collect::<Vec<R>>()
    };
    std::thread::scope(|scope| {
        let runs: Vec<_> = (0..workers.clamp(1, items.len().max(1))).map(|_| scope.spawn(work)).collect();
        runs.into_iter().flat_map(|r| r.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic))).collect()
    })
}

/// The volume and outside area of the one body.
fn volume_and_area(s: &Session) -> (f64, f64) {
    let st = s.model.state();
    let m = solidcraft_kernel::measure(&st.bodies[0].body).unwrap();
    (m.volume, m.area)
}

/// #29672: a 1.2 mm wall inside a modelled M12x1.75 rod uses up its whole thread, so the
/// cavity is the plain cylinder of the thread's root inset by the wall. The shell was refused
/// ("its offset by 1.2 is not proved regular"), and before that ran for minutes.
///
/// The basic profile (ISO 68-1) is 5/8 of its triangle's height deep, so the root radius is
/// `R = 6 - 5 sqrt(3) / 16 * 1.75` = 5.0528, and the ridge there is `3/4 * 1.75` = 1.3125 wide.
/// Its 30 degree flanks each move `1.2 sec 30` = 1.3856 along the axis into it while the root
/// sinks by 1.2 and uncovers `1.2 tan 30` = 0.6928 more a side: 1.3125 - 2 (1.3856 - 0.6928)
/// is -0.07, so nothing of the ridge is left at the root's inset, and less further out.
#[test]
fn a_modelled_m12_rod_shell_keeps_a_sealed_cavity() {
    let core = 6.0 - 5.0 * 3.0_f64.sqrt() / 16.0 * 1.75 - 1.2;
    let cavity_area = std::f64::consts::PI * core * core;
    // closed, the cavity ends 1.2 short of both caps; with the bottom open it runs out there
    for (faces, height, shells) in [(json!([]), 14.0 - 2.4, 2), (json!([[0, 0, 0]]), 14.0 - 1.2, 1)] {
        let mut s = crate::session();
        run(&mut s, "solid.cylinder", json!({"radius": 6, "height": 14, "base": [0, 0, 0], "axis": "Z", "operation": "new", "body_name": "Part"}));
        run(&mut s, "solid.thread", json!({"face": [0, -6, 7], "designation": "M12x1.75", "modeled": true}));
        let solid = volume(&s);
        run(&mut s, "solid.shell", json!({"faces": faces, "thickness": 1.2, "body": "Part"}));
        let st = s.model.state();
        assert_eq!(st.bodies.len(), 1);
        let body = &st.bodies[0].body;
        assert_eq!(body.shell_count(), shells, "open faces {faces}");
        assert!(body.validity().is_empty(), "{:?}", body.validity());
        let removed = solid - volume(&s);
        let want = cavity_area * height;
        assert!((removed - want).abs() < 1e-6 * solid, "open faces {faces}: removed {removed}, want {want}");
    }
}

/// #20056, #21312: a loft between two rounded rectangles, shelled outward or to both sides of its
/// surface, was refused ("how far its neighbours extend to meet it has no certified bound"): its
/// flat walls are true planes, tangent to the curved walls at the corners, and the rule for
/// tangent walls knew two curved ones only.
///
/// Four lofts, shelled closed and with the top open: the plain one, one that keeps its corners'
/// radius, one leaning to a side, and one that widens upward to larger corners. The volumes do
/// not come from a shell of the app: at a height `z` the shell's section lies between two
/// outlines, each the curved walls' own points moved along their normals (`x + d n`, from the
/// loft's control points) joined by straight lines, and the area between them is integrated
/// over the height by a script outside the app. The same script gives the volumes of the eight
/// inward shells of these lofts, which already built, to 0.0002 mm³.
#[test]
fn a_loft_between_two_rounded_rectangles_shells_outward() {
    /// A rectangle's two corners and its corners' radius.
    type Rounded = ([i32; 2], [i32; 2], i32);
    // the two sections, the height, a point on the top, and the volumes of a 2 mm wall: outward
    // closed and open at the top, both sides closed and open at the top
    let lofts: [(Rounded, Rounded, i32, [i32; 2], [f64; 4]); 4] = [
        (([-30, -20], [30, 20], 6), ([-20, -15], [20, 15], 8), 25, [0, 0], [17123.5647, 14362.2965, 15352.1241, 13057.1084]),
        (([-25, -25], [25, 25], 5), ([-17, -17], [17, 17], 5), 20, [0, 0], [15968.8949, 13234.5246, 14168.2154, 11894.2924]),
        (([-30, -20], [30, 20], 6), ([-14, -11], [26, 19], 8), 25, [6, 4], [17283.1330, 14513.0475, 15479.6190, 13184.4341]),
        (([-20, -15], [20, 15], 5), ([-40, -30], [40, 30], 14), 30, [0, 0], [27741.7964, 16918.9695, 25186.7689, 15908.5774]),
    ];
    let shell = |(bottom, top, height, at, volumes): &(Rounded, Rounded, i32, [i32; 2], [f64; 4])| {
        let mut wrong = Vec::new();
        let ways = [("outside", false), ("outside", true), ("both", false), ("both", true)];
        for ((direction, open), want) in ways.into_iter().zip(volumes) {
            let mut s = Session::default();
            for (z, (p0, p1, radius)) in [(0, bottom), (*height, top)] {
                run(&mut s, "sketch.create", json!({"plane": "XY", "offset": z, "name": format!("At {z}")}));
                run(&mut s, "sketch.rectangle.rounded", json!({"p0": p0, "p1": p1, "radius": radius}));
                run(&mut s, "sketch.finish", json!({}));
            }
            let sections = json!([{"sketch": "At 0"}, {"sketch": format!("At {height}")}]);
            run(&mut s, "solid.loft", json!({"sections": sections, "body_name": "Body1"}));
            let faces = if open { json!([[at[0], at[1], height]]) } else { json!([]) };
            let case = format!("{bottom:?} to {top:?}, {direction}, top open {open}");
            let p = json!({"body": "Body1", "faces": faces, "thickness": "2 mm", "direction": direction});
            if let Err(e) = s.execute("solid.shell", &p) {
                wrong.push(format!("{case}: {e}"));
                continue;
            }
            let (volume, _) = volume_and_area(&s);
            let st = s.model.state();
            let body = &st.bodies[0].body;
            let shells = if open { 1 } else { 2 };
            if (volume - want).abs() > 2e-3 || body.shell_count() != shells || !body.validity().is_empty() {
                wrong.push(format!("{case}: volume {volume}, not {want}; {} shells; {:?}", body.shell_count(), body.validity()));
            }
        }
        wrong
    };
    let wrong: Vec<String> = on_workers(&lofts, |loft| shell(loft)).into_iter().flatten().collect();
    assert!(wrong.is_empty(), "{} of 16 shells: {wrong:#?}", wrong.len());
}

/// #21873: the same M12x1.75 rod with a hole of radius 1.5, 4 mm deep, in its top. A 1.225 mm
/// wall uses up the thread as above, and the hole's faces lie inside the thread's root, so the
/// cavity is the root's cylinder inset by the wall, less the hole grown by the wall: radius
/// 2.725 from 1.225 mm under the hole's floor up to the cavity's top. The hole's faces are none
/// of the thread's, so the rod was not read as one whose thread the wall uses up, and every
/// piece of both flanks was offset.
#[test]
fn a_modelled_m12_rod_with_a_hole_in_its_end_shell_keeps_the_cores_cavity() {
    let wall = 1.225;
    let core = 6.0 - 5.0 * 3.0_f64.sqrt() / 16.0 * 1.75 - wall;
    let grown = std::f64::consts::PI * (1.5 + wall) * (1.5 + wall);
    // Closed, the cavity ends a wall short of both caps. An opened cap, the bottom or the top
    // with the hole in it, lets it run out there. With the top open the cavity runs round the
    // hole's wall up to the opening, so that wall stands free: a second body, as it is for a
    // plain cylinder with this hole. Each case: the cavity's length, the grown hole's, the
    // bodies and the shells of each.
    let cases = [
        (json!([]), 14.0 - 2.0 * wall, 4.0, 1, 2),
        (json!([[0, 0, 0]]), 14.0 - wall, 4.0, 1, 1),
        (json!([[0, 3, 14]]), 14.0 - wall, 4.0 + wall, 2, 1),
    ];
    for (faces, height, hole, bodies, shells) in cases {
        let mut s = crate::session();
        run(&mut s, "solid.cylinder", json!({"radius": 6, "height": 14, "base": [0, 0, 0], "axis": "Z", "operation": "new", "body_name": "Part"}));
        run(&mut s, "solid.thread", json!({"face": [0, -6, 7], "designation": "M12x1.75", "modeled": true}));
        run(&mut s, "solid.cylinder", json!({"radius": 1.5, "height": 5, "base": [0, 0, 10], "axis": "Z", "operation": "cut", "targets": ["Part"]}));
        let solid = volume(&s);
        run(&mut s, "solid.shell", json!({"faces": faces, "thickness": wall, "body": "Part"}));
        let st = s.model.state();
        assert_eq!(st.bodies.len(), bodies, "open faces {faces}");
        for part in &st.bodies {
            assert_eq!(part.body.shell_count(), shells, "open faces {faces}");
            assert!(part.body.validity().is_empty(), "{:?}", part.body.validity());
        }
        let removed = solid - volume(&s);
        let want = std::f64::consts::PI * core * core * height - grown * hole;
        assert!((removed - want).abs() < 1e-6 * solid, "open faces {faces}: removed {removed}, want {want}");
    }
}

/// #32234: a 60 m × 40 m × 25 m block with every edge rounded at 5 m, hollowed to 3 m walls with
/// no face open. With its corner at the origin or 10 mm from it, the shell was refused ("Control
/// Net doubles back on itself"): the pole of the cavity's corner patch, one point, was noise of
/// 7e-12 the check read as the patch folding. It built 1000 mm out.
///
/// The volume by hand: a block a × b × c with every edge and corner rounded at r holds
/// ABC + 2r(AB + BC + CA) + πr²(A + B + C) + 4πr³/3 with A = a − 2r, B = b − 2r, C = c − 2r. The
/// outside is that at r = 5000, the cavity that of 54000 × 34000 × 19000 at r = 2000:
/// 16200000000000 + 2151000000000π.
#[test]
fn shell_rounded_block_at_the_origin_with_a_noisy_corner_pole() {
    let want = 16_200_000_000_000.0 + 2_151_000_000_000.0 * std::f64::consts::PI;
    for o in [0.0, 10.0, 1000.0] {
        let at = |x: f64, y: f64, z: f64| [x + o, y + o, z + o];
        let mut edges = Vec::new();
        for (y, z) in [(0.0, 0.0), (0.0, 25000.0), (40000.0, 0.0), (40000.0, 25000.0)] {
            edges.push(at(30000.0, y, z));
        }
        for (x, z) in [(0.0, 0.0), (0.0, 25000.0), (60000.0, 0.0), (60000.0, 25000.0)] {
            edges.push(at(x, 20000.0, z));
        }
        for (x, y) in [(0.0, 0.0), (0.0, 40000.0), (60000.0, 0.0), (60000.0, 40000.0)] {
            edges.push(at(x, y, 12500.0));
        }
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": 60000.0, "width": 40000.0, "height": 25000.0, "corner": at(0.0, 0.0, 0.0)}));
        run(&mut s, "solid.fillet", json!({"edges": edges, "radius": 5000.0}));
        run(&mut s, "solid.shell", json!({"faces": [], "thickness": 3000.0}));
        let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
        assert!(errors.is_empty(), "corner at {o}: {errors:?}");
        let st = s.model.state();
        assert_eq!(st.bodies.len(), 1, "corner at {o}: one body");
        let body = &st.bodies[0].body;
        assert_eq!(body.shell_count(), 2, "corner at {o}: the outside and the cavity");
        assert!(body.validity().is_empty(), "corner at {o}: {:?}", body.validity());
        let got = volume(&s);
        assert!((got - want).abs() < 1e-9 * want, "corner at {o}: shell volume {got}, want {want}");
    }
}

/// The hole splits the top. Opening its larger piece leaves the smaller piece solid
/// where the enlarged bore (radius 6) meets the inset bar (radius 18).
#[test]
fn shell_keeps_the_wall_of_a_cross_hole_at_the_open_rim() {
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "radius": 20, "height": 30, "axis": "Z", "operation": "new", "body_name": "A"}));
    run(&mut s, "solid.cylinder", json!({"base": [-40, 12, 28], "radius": 4, "height": 80, "axis": "X", "operation": "cut", "targets": ["A"]}));
    run(&mut s, "solid.shell", json!({"thickness": 2, "direction": "inside", "faces": [[0, -18.6, 30]]}));
    sound(&s);
    let m = s.execute("inspect.measure", &json!({})).unwrap();
    let got = m["total"]["volume_mm3"].as_f64().unwrap();
    // Integrating the two circular segments on either side of the hole, as in
    // solidcore-ops' test of the same name, gives the cut bar less its cavity.
    let want = 36_422.812_973 - 26_479.609_337;
    assert!((got - want).abs() < 0.01, "shell volume {got}, want {want}");
}

/// The bore touches the top along y = 3. Only the picked side opens.
/// Volumes from the circular segments in the corresponding solidcore-ops test.
#[test]
fn shell_opens_the_picked_piece_when_the_cross_hole_touches_the_end() {
    for (y, want) in [(12, 11_819.852_144), (-6, 11_412.585_446)] {
        let mut s = crate::session();
        run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "radius": 20, "height": 30, "axis": "Z", "operation": "new", "body_name": "A"}));
        run(&mut s, "solid.cylinder", json!({"base": [-40, 3, 25], "radius": 5, "height": 80, "axis": "X", "operation": "cut", "targets": ["A"]}));
        run(&mut s, "solid.shell", json!({"thickness": 2, "direction": "inside", "faces": [[0, y, 30]]}));
        sound(&s);
        let got = volume(&s);
        assert!((got - want).abs() < 0.01, "pick y = {y}: shell volume {got}, want {want}");
    }
}

/// #41917: the hole at y = 12 cuts the bar's top edge, and moved in by the wall it touches the
/// inset of the bar's side. The shell had no wall round it, and said nothing, whether or not a
/// second hole lay below the top. The volume is integrated level by level from the sizes, as in
/// solidcore-ops' `shell_keeps_the_wall_of_a_hole_at_the_rim_beside_a_second_hole`.
#[test]
fn a_shelled_bar_keeps_the_wall_round_a_hole_at_its_rim_beside_a_lower_hole() {
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "radius": 20, "height": 30, "axis": "Z", "operation": "new", "body_name": "Bar"}));
    for (y, z, radius) in [(12, 28, 4), (-10, 27, 2)] {
        run(
            &mut s,
            "solid.cylinder",
            json!({"base": [-40, y, z], "radius": radius, "height": 80, "axis": "X", "operation": "cut", "targets": ["Bar"]}),
        );
    }
    run(&mut s, "solid.shell", json!({"thickness": 2, "direction": "inside", "faces": [[0, 2, 30]]}));
    sound(&s);
    let got = volume(&s);
    assert!((got - 10_885.419_5).abs() < 0.05, "shell volume {got}");
}

/// The issue's loft: an ellipse, a circle and a slot, one above the other, shelled with the top
/// open where `wall` is given.
fn ellipse_circle_slot_loft(wall: Option<f64>) -> Session {
    let ellipse = [
        [12.908635044673202, 0.0],
        [9.127783375950735, 6.375299271405333],
        [7.904259294410194e-16, 9.016034693808734],
        [-9.127783375950733, 6.375299271405334],
        [-12.908635044673202, 1.1041458028774354e-15],
        [-9.127783375950735, -6.375299271405333],
        [-2.371277788323058e-15, -9.016034693808734],
        [9.127783375950731, -6.375299271405336],
        [12.908635044673202, 0.0],
    ];
    let (x, y, tip) = (6.707281902343743, 9.390194663281239, 16.09747656562498);
    let mut s = crate::session();
    let on = |s: &mut Session, origin: [f64; 3], name: &str| {
        run(s, "sketch.create", json!({"plane": {"origin": origin, "x_dir": [1.0, 0.0, 0.0], "y_dir": [0.0, 1.0, 0.0]}, "name": name}));
    };
    on(&mut s, [0.0, 0.0, 0.0], "LB0");
    run(&mut s, "sketch.spline.fit_point", json!({"points": ellipse}));
    run(&mut s, "sketch.finish", json!({}));
    on(&mut s, [-2.923332272486401, -1.232101095889813, 8.67467950074909], "LB1");
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 12.045360454161685}));
    run(&mut s, "sketch.finish", json!({}));
    on(&mut s, [0.0, 1.7284707238788437, 17.34935900149818], "LB2");
    run(&mut s, "sketch.line", json!({"points": [[-x, -y], [x, -y]]}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [x, -y], "through": [tip, 0.0], "end": [x, y]}));
    run(&mut s, "sketch.line", json!({"points": [[x, y], [-x, y]]}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [-x, y], "through": [-tip, 0.0], "end": [-x, -y]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": "LB0"}, {"sketch": "LB1"}, {"sketch": "LB2"}], "operation": "new", "body_name": "B"}));
    if let Some(wall) = wall {
        run(&mut s, "solid.shell", json!({"faces": [[0.3, 0.1, 17.34935900149818]], "thickness": wall}));
    }
    s
}

/// #37302: two neighbouring sides of this loft meet along their seam on the +X side, turned from
/// each other by up to θ = 34.3° (at the ellipse, whose closed spline has a corner there) and by
/// under 5° above the circle. The inner edge between them is where the sides' offsets meet, which
/// for a wall `t` is `t / cos(θ/2)` from the seam: from `t` to 1.047 `t`. The offsets also cross
/// on a second curve through a point of that edge, and at some walls the edge turned onto it, up
/// to 2 mm from the seam, one side's offset carried on past it: the wall there was too thick, and
/// the part up to 0.26 mm³ too large. The volume runs smoothly with the wall.
#[test]
fn shell_keeps_to_the_seam_of_two_loft_sides() {
    let mut outer = ellipse_circle_slot_loft(None);
    let edges = outer.execute("model.edges", &json!({"body": "B"})).unwrap();
    let index = edges["edges"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| {
            let name = e["name"].as_str().unwrap_or_default();
            name.contains("F4:side:s1#4") && name.contains("F4:side:s1#5")
        })
        .and_then(|e| e["index"].as_u64())
        .unwrap();
    let seam = usize::try_from(index).unwrap();
    let mut volumes = Vec::new();
    for wall in [0.77, 0.772, 0.774] {
        let mut s = ellipse_circle_slot_loft(Some(wall));
        sound(&s);
        volumes.push(volume(&s));
        let edges = s.execute("model.edges", &json!({"body": "B"})).unwrap();
        let mids: Vec<serde_json::Value> = edges["edges"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| {
                let name = e["name"].as_str().unwrap_or_default();
                name.contains("inner(F4:side:s1#4)") && name.contains("inner(F4:side:s1#5)")
            })
            .map(|e| e["mid"].clone())
            .collect();
        assert!(!mids.is_empty(), "wall {wall}: no inner edge at the seam: {edges}");
        let said = outer.execute("inspect.distance_to_body", &json!({"body": "B", "points": mids})).unwrap();
        for (mid, hit) in mids.iter().zip(said["results"].as_array().unwrap()) {
            let distance = hit["distance_mm"].as_f64().unwrap().abs();
            assert!((distance - wall).abs() < 0.01, "wall {wall}: {mid} is {distance} mm from the loft");
            let body = &outer.model.state().bodies[0].body;
            let p: [f64; 3] = serde_json::from_value(mid.clone()).unwrap();
            let aside = solidcraft_kernel::edge_distance(body, seam, cad_values::Vec3::new(p[0], p[1], p[2])).unwrap().unwrap();
            assert!(aside > wall - 0.01 && aside < 1.047 * wall + 0.01, "wall {wall}: {mid} is {aside} mm from the seam");
        }
    }
    let bend = volumes[1] - 0.5 * (volumes[0] + volumes[2]);
    assert!(bend.abs() < 0.01, "volumes {volumes:?}");
}

/// #37596: two blocks cut by turned slots, from its review. Both shells are right, and both were
/// refused once a hollow lost inside a shell was looked for: a slot's grown side reaches several
/// walls past the edge where it meets the next wall at a small angle, and the solid there was
/// taken for a lost hollow.
///
/// Each volume is worked out without the kernel: the block less its cuts, less the hollow. The
/// hollow is the block moved in by the wall, up to the opened face, less each cut grown by it.
/// The first part's corners are rounded at 5.827 and one round is open, so there it is an outline
/// times a height; the second is all convex pieces, added and taken away by inclusion-exclusion.
#[test]
fn right_shells_beside_slots_at_small_angles_are_not_refused() {
    let slot = |[l, w, h]: [f64; 3], axis: [f64; 3], angle: f64, translate: [f64; 3]| {
        vec![
            ("solid.box", json!({"corner": [-l / 2.0, -w / 2.0, 0.0], "length": l, "width": w, "height": h, "operation": "new", "body_name": "T"})),
            ("solid.move", json!({"bodies": ["T"], "origin": [0, 0, 0], "axis": axis, "angle": angle, "translate": translate})),
            ("solid.combine", json!({"target": "A", "tools": ["T"], "operation": "cut"})),
        ]
    };
    let block = |[l, w, h]: [f64; 3]| {
        ("solid.box", json!({"corner": [-l / 2.0, -w / 2.0, 0.0], "length": l, "width": w, "height": h, "operation": "new", "body_name": "A"}))
    };
    let up = [0.0, 0.0, 1.0];
    let mut rounded = vec![block([36.134, 35.105, 17.267])];
    let edges: Vec<_> = [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)].map(|(x, y)| [x * 18.067, y * 17.5525, 8.6335]).to_vec();
    rounded.push(("solid.fillet", json!({"edges": edges, "radius": 5.827})));
    rounded.extend(slot([22.476, 5.854, 20.267], up, 158.482, [6.251182, -8.35499, -1.0]));
    rounded.push(("solid.shell", json!({"body": "A", "faces": [[16.360311213974015, -15.845811213974011, 8.6335]], "thickness": 1.0})));
    let mut crossed = vec![block([29.578, 24.367, 18.145])];
    crossed.extend(slot([22.025, 3.247, 21.145], [-0.831, -0.053, 0.238], 76.065, [0.325358, -9.040157, -1.0]));
    crossed.extend(slot([24.815, 4.123, 21.145], up, 127.969, [8.991712, 0.316771, 11.259]));
    crossed.push(("solid.shell", json!({"body": "A", "faces": [[-0.3718239272130167, 10.73047271490835, 0.0]], "thickness": 2.0})));
    for (part, commands, want) in [("one round open", rounded, 4963.0678), ("open below", crossed, 6377.1940)] {
        let mut s = crate::session();
        for (command, params) in commands {
            run(&mut s, command, params);
        }
        let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
        assert!(errors.is_empty(), "{part}: {errors:?}");
        let got = volume(&s);
        assert!((got - want).abs() < 1e-3, "{part}: {got}, not {want}");
    }
}

/// An outward or two-sided shell cuts its cavity without reading the picks, so a pick that lies on
/// no face has to be refused before it: left out, the shell would open one face of the two asked
/// for and say nothing. In both directions, with the missed pick first or last, on a box and on a
/// round body, whose own pick alone builds.
#[test]
fn an_outward_shell_refuses_a_pick_that_misses_the_body() {
    for round in [false, true] {
        let mut s = Session::default();
        if round {
            run(&mut s, "solid.cylinder", json!({"radius": 15, "height": 20}));
        } else {
            run(&mut s, "solid.box", json!({"length": 30, "width": 30, "height": 20, "corner": [-15, -15, 0]}));
        }
        let before = s.doc.to_json();
        for direction in ["outside", "both"] {
            for faces in [json!([[0, 0, 20], [0, 0, 60]]), json!([[0, 0, 60], [0, 0, 20]])] {
                let error = s.execute("solid.shell", &json!({"body": "Body1", "faces": faces, "thickness": 2, "direction": direction}));
                let error = error.expect_err("a pick 40 mm above the body").to_string();
                assert!(error.contains("no face at"), "{direction} {faces}, round {round}: {error}");
                assert_eq!(s.doc.to_json(), before, "a refused shell must preserve the design");
            }
        }
        run(&mut s, "solid.shell", json!({"body": "Body1", "faces": [[0, 0, 20]], "thickness": 2, "direction": "both"}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "round {round}");
    }
}

/// The opening ends in an inside corner, on the step's flat: the wall on that flat runs right up
/// to the opening. It ended 5 mm short of it, with no warning, where the open face was pushed out
/// before the cut. In section (xz) the solid is 40 × 10 + 20 × 10 = 600 mm², 30 mm long.
///
/// - Outside, 2 mm: the outer shape is 44 × 14 + 22 × 10 = 836 mm² in section, 34 mm long.
/// - Both sides, 2 mm: the outer shape is 42 × 12 + 21 × 10 = 714 mm², 32 mm long, and the hollow
///   38 × 8 + 19 × 10 = 494 mm², 28 mm long.
#[test]
fn a_shell_grown_outward_keeps_the_wall_beside_an_opening_in_an_inside_corner() {
    for (direction, want) in [("outside", 836.0 * 34.0 - 600.0 * 30.0), ("both", 714.0 * 32.0 - 494.0 * 28.0)] {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10}));
        run(&mut s, "solid.box", json!({"corner": [0, 0, 10], "length": 20, "width": 30, "height": 10, "operation": "join"}));
        run(&mut s, "solid.shell", json!({"faces": [[20, 15, 15]], "thickness": 2, "direction": direction}));
        sound(&s);
        let got = volume(&s);
        assert!((got - want).abs() < 1e-6 * want, "{direction}: volume {got}, want {want}");
    }
}

/// #42475, three of bherbruck's blocks with a narrower one on top, open at the flat beside it, with their
/// volumes by hand: the hollow pushed out through the flat took the foot of the upper block's wall.
#[test]
fn a_shell_grown_outward_keeps_the_foot_of_the_wall_beside_an_open_flat() {
    let cases = [
        ([84.274, 77.138, 17.961], [84.274, 42.426, 23.187], [0.0, 15.428], [42.137, 67.496], 1.581, 38_402.733),
        ([37.773, 30.786, 13.063], [37.773, 16.933, 9.008], [0.0, 6.157], [18.8865, 26.938], 2.417, 13_770.996),
        ([98.831, 82.5, 29.634], [49.416, 82.5, 33.052], [19.766, 0.0], [84.0065, 41.25], 5.566, 215_287.081),
    ];
    for ([l, w, h], [l2, w2, h2], [x, y], [px, py], t, want) in cases {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": l, "width": w, "height": h}));
        run(&mut s, "solid.box", json!({"corner": [x, y, h], "length": l2, "width": w2, "height": h2, "operation": "join"}));
        run(&mut s, "solid.shell", json!({"faces": [[px, py, h]], "thickness": t, "direction": "outside"}));
        sound(&s);
        let got = volume(&s);
        assert!((got - want).abs() < 0.001, "{l} x {w} x {h}: volume {got}, want {want}");
    }
}

/// #42475, a turned step: a cylinder of radius 10 on one of radius 20, each 10 mm high, open at the
/// upper one's side. The hollow used to be pushed out through that side and took the wall on the
/// flat all round it, 785 mm³. The upper cylinder's top comes out as a loose disc, as its side is
/// open: it is counted in.
#[test]
fn a_turned_step_shelled_outward_keeps_the_wall_beside_its_opening() {
    use std::f64::consts::PI;
    let (out, body) = (22.0 * 22.0 * 14.0 + 10.0 * 10.0 * 10.0, 20.0 * 20.0 * 10.0 + 10.0 * 10.0 * 10.0);
    let both = (21.0 * 21.0 * 12.0 + 10.0 * 10.0 * 10.0) - (19.0 * 19.0 * 8.0 + 10.0 * 10.0 * 10.0);
    for (direction, want) in [("outside", PI * (out - body)), ("both", PI * both)] {
        let mut s = crate::session();
        run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 10}));
        run(&mut s, "solid.cylinder", json!({"base": [0, 0, 10], "radius": 10, "height": 10, "operation": "join"}));
        run(&mut s, "solid.shell", json!({"body": "Body1", "faces": [[10, 0, 15]], "thickness": 2, "direction": direction}));
        let got = volume(&s);
        assert!((got - want).abs() < 1e-6 * want, "{direction}: volume {got}, want {want}");
    }
}

/// #42475, as bherbruck found it: a 60 x 40 x 30 block with a 12 mm round along one edge of its top, open at
/// the top. Nothing of the grown body lies past the flat, but the flat runs into the round, so pushed out it
/// takes the round along and cut 830 mm³ out of its wall at 2 mm.
///
/// By hand (#42675): the round's wall is whole up to the edge where the round meets the top, so the
/// grown round has the radius `r + t` and ends there in a step, square to the top. What is left is that
/// body less the block. It ran out thin toward the top before. With a wall as thick as a third of the round
/// it doesn't: there the grown round stays the one that runs level into the top, of the radius `r - t`.
#[test]
fn a_shell_grown_outward_keeps_the_wall_of_a_round_beside_an_open_flat() {
    let (l, w, h, r) = (60.0, 40.0, 30.0, 12.0);
    let corner = |r: f64| (1.0 - std::f64::consts::PI / 4.0) * r * r;
    for t in [1.0, 2.0, 4.0] {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": l, "width": w, "height": h}));
        run(&mut s, "solid.fillet", json!({"edges": [[l, w / 2.0, h]], "radius": r}));
        run(&mut s, "solid.shell", json!({"faces": [[10, w / 2.0, h]], "thickness": t, "direction": "outside"}));
        sound(&s);
        let round = (h - r + t) * (r + t) + std::f64::consts::PI / 4.0 * (r + t) * (r + t);
        let grown = if t < 4.0 { (l - r + t) * (h + t) + round } else { (l + 2.0 * t) * (h + t) - corner(r - t) };
        let want = grown * (w + 2.0 * t) - (l * h - corner(r)) * w;
        let got = volume(&s);
        assert!((got - want).abs() < 1e-6 * want, "{t} mm: volume {got}, want {want}");
    }
}

/// #42230, bherbruck's measurements: the hollow pushed out through an opening went on into the wall of
/// what stands across a gap. Two blocks a gap apart in one body, the four parts of the issue with their
/// volumes by hand; and a U with the inner face of one arm open, at three sizes and slots from 1.25 to 4
/// walls wide, all too small before.
///
/// The U by hand, in its section: the outer body is the rectangle grown by `o` on each side, less the
/// slot with the wall `o` on its floor and on the other arm. The hollow is the rectangle shrunk by `i`,
/// less the slot, `i` deeper and wider on the other arm's side; the open face stays in both.
#[test]
fn a_shell_grown_outward_keeps_the_wall_across_a_gap() {
    let blocks = [
        ([100.0, 80.0, 60.0], [110.0, 10.0, 0.0, 70.0, 60.0, 50.0], [100.0, 40.0, 30.0], 5.0, "outside", 307_500.0),
        ([38.17, 36.4, 33.49], [39.17, 0.0, 0.0, 47.66, 31.05, 29.44], [38.17, 15.525, 14.72], 1.0, "both", 14_151.57),
        ([31.17, 31.4, 37.2], [32.17, 0.0, 0.0, 38.92, 37.51, 31.26], [32.17, 15.7, 15.63], 1.0, "outside", 13_842.60),
        ([171.57, 155.27, 102.53], [179.57, 0.0, 0.0, 125.99, 155.17, 115.52], [179.57, 77.585, 51.265], 8.0, "outside", 1_834_443.38),
    ];
    for ([l, w, h], [x, y, z, l2, w2, h2], pick, t, direction, want) in blocks {
        let mut s = crate::session();
        // The block whose face is opened comes first: the last pair is refused the other way round, on
        // `main` too, as a face can't be offset across a gap of exactly the wall there.
        let (one, two) = ([0.0, 0.0, 0.0, l, w, h], [x, y, z, l2, w2, h2]);
        for [x, y, z, l, w, h] in if pick[0] < x { [one, two] } else { [two, one] } {
            run(&mut s, "solid.box", json!({"corner": [x, y, z], "length": l, "width": w, "height": h, "operation": "new"}));
        }
        run(&mut s, "solid.combine", json!({"target": "Body1", "tools": ["Body2"], "operation": "join"}));
        run(&mut s, "solid.shell", json!({"faces": [pick], "thickness": t, "direction": direction}));
        let got = volume(&s);
        assert!((got - want).abs() < 0.01, "{l} x {w} x {h}, {direction} {t}: volume {got}, want {want}");
    }
    for size in [40.0, 100.0, 400.0] {
        let (arm, h, floor, w, t) = (0.3 * size, 0.5 * size, 0.15 * size, 0.4 * size, 0.04 * size);
        for walls in [1.25, 1.5, 2.0, 2.5, 4.0] {
            let slot = walls * t;
            let l = 2.0 * arm + slot;
            for (direction, o, i) in [("outside", t, 0.0), ("both", t / 2.0, t / 2.0)] {
                let mut s = crate::session();
                run(&mut s, "solid.box", json!({"length": l, "width": w, "height": h}));
                run(&mut s, "solid.box", json!({"corner": [arm, 0, floor], "length": slot, "width": w, "height": h - floor, "operation": "cut"}));
                run(&mut s, "solid.shell", json!({"faces": [[arm, w / 2.0, (h + floor) / 2.0]], "thickness": t, "direction": direction}));
                sound(&s);
                let deep = h - floor;
                let outer = ((l + 2.0 * o) * (h + 2.0 * o) - (slot - o) * deep) * (w + 2.0 * o);
                let hollow = ((l - 2.0 * i) * (h - 2.0 * i) - (slot + i) * deep) * (w - 2.0 * i);
                let (got, want) = (volume(&s), outer - hollow);
                assert!((got - want).abs() < 1e-6 * want, "{size} mm {direction}, slot of {walls} walls: volume {got}, want {want}");
            }
        }
    }
}

/// #42475: a picked face that runs smoothly into its neighbours moves out with them, so a hollow
/// cut flush ends a wall short of it and the shell would come out closed, with nothing said. It has
/// to be open. A block with one rounded end (a half cylinder of radius `r`, the block's sides its
/// tangents) and a slot with two, at three sizes, open at the rounded end, and at the rounded end
/// and the flat top at once.
///
/// By hand, in the plan: the opened face stays where it is and only the closed ones move, as on a box with a
/// side opened. So the side walls outside end square where the rounded end begins, the floor and the lid
/// end with its round of radius `r`, and nothing stands over the opening (#42675): the outside is
/// `(l + t) 2 (r + t) + π r² / 2` over `h + 2 t`, 6966.4707 mm³ of wall at 40 mm. Before, the walls, the floor and
/// the lid ran on to an arc of radius `r + t`, 7486.5666 mm³, while the same end drawn as one sketch came out
/// flush. A second rounded end is closed and grows to `π (r + t)² / 2`; with the top open there is no lid. To both
/// sides the hollow is smaller than the rounded end: beyond it the floor is left, the lid where the top is
/// closed, and the inner half of the side walls until it meets the end's arc. The pick lies beside
/// the hollow's rounded end there: it opens all the same (#42154).
#[test]
fn a_shell_grown_outward_opens_a_face_that_runs_smoothly_into_its_neighbours() {
    use std::f64::consts::PI;
    for size in [40.0, 100.0, 400.0] {
        let (l, r, h, t) = (0.9 * size, 0.27 * size, 0.3 * size, 0.05 * size);
        for (direction, o, i) in [("outside", t, 0.0), ("both", t / 2.0, t / 2.0)] {
            for (two_ends, top) in [(false, false), (true, false), (false, true)] {
                let mut s = crate::session();
                run(&mut s, "solid.box", json!({"corner": [0, -r, 0], "length": l, "width": 2.0 * r, "height": h}));
                run(&mut s, "solid.cylinder", json!({"base": [l, 0, 0], "radius": r, "height": h, "operation": "join"}));
                if two_ends {
                    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "radius": r, "height": h, "operation": "join"}));
                }
                let mut faces = vec![json!([l + r * 0.6, r * 0.8, h / 2.0])];
                if top {
                    faces.push(json!([l / 2.0, 0, h]));
                }
                let shell = json!({"faces": faces, "thickness": t, "direction": direction});
                run(&mut s, "solid.shell", shell);
                sound(&s);
                let (outer_height, hollow_height) = if top { (h + o, h - i) } else { (h + 2.0 * o, h - 2.0 * i) };
                // the plan of the body with its walls `d` outside it (inside where negative), flush with the opened round
                let plan = |d: f64| {
                    let far = if two_ends { l * 2.0 * (r + d) + PI / 2.0 * (r + d) * (r + d) } else { (l + d) * 2.0 * (r + d) };
                    far + PI / 2.0 * r * r
                };
                let along = (r * r - (r - i) * (r - i)).sqrt();
                let run_on = r * r * cad_geom::det::asin(along / r) - (r - i) * along;
                let (got, want) = (volume(&s), plan(o) * outer_height - (plan(-i) - run_on) * hollow_height);
                assert!((got - want).abs() < 1e-6 * want, "{size} mm {direction}, two ends {two_ends}, top {top}: volume {got}, want {want}");
            }
        }
    }
}
