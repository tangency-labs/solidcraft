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

/// The volume left of the block `[length, width, height]` named A shelled `wall` with the face at
/// `open` left out, or the refusal. Each slot is a box `(corner, size, angle, to)` turned by
/// `angle` degrees about the z axis through the origin, moved by `to` and cut out of A.
#[allow(clippy::type_complexity)] // a row of the tests below
fn turned_slots_shelled(
    [length, width, height]: [f64; 3],
    slots: &[([f64; 3], [f64; 3], f64, [f64; 3])],
    open: [f64; 3],
    wall: f64,
) -> Result<f64, String> {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": length, "width": width, "height": height, "operation": "new", "body_name": "A"}));
    for (i, (corner, [l, w, h], angle, to)) in slots.iter().enumerate() {
        let name = format!("S{i}");
        run(&mut s, "solid.box", json!({"corner": corner, "length": l, "width": w, "height": h, "operation": "new", "body_name": name}));
        run(&mut s, "solid.move", json!({"bodies": [name], "origin": [0, 0, 0], "axis": [0, 0, 1], "angle": angle, "translate": to}));
        run(&mut s, "solid.combine", json!({"target": "A", "tools": [name], "operation": "cut"}));
    }
    s.execute("solid.shell", &json!({"faces": [open], "thickness": wall})).map_err(|e| e.to_string())?;
    sound(&s);
    Ok(volume(&s))
}

/// #38534: four turned slots in a block, shelled 2.5 with the bottom open. By hand, layer by
/// layer: the block less the slots is 11747.842. The hollow is the block moved in by 2.5, from
/// the bottom up to 2.5 under the top, less each slot grown by 2.5 to every side. Its area is
/// 237.245348 up to 7.959040 (2.5 under the third and the fourth slot), 39.657174 up to 11.627507,
/// 96.082475 up to 14.959040, 202.801358 up to 17.102299, and the whole 19 x 25 = 475 up to 17.5:
/// 1888.245 + 145.481 + 320.102 + 434.656 + 188.908 = 2977.392. That leaves 8770.450.
///
/// The part has a sliver of a floor, 0.0087 x 0.0325, and the check of the wall found no point
/// inside it, so the shell was refused.
#[test]
fn a_block_with_four_turned_slots_and_a_sliver_of_a_floor_is_shelled() {
    let got = turned_slots_shelled(
        [30.0, 24.0, 20.0],
        &[
            ([-4.3067365, -4.8251095, 10.45904], [8.613473, 9.650219, 2.0], 44.99999063801583, [11.178148, 14.212831, 0.0]),
            ([-13.822536, -4.4915975, 10.45904], [27.645072, 8.983195, 4.1432590000000005], 255.00002334312904, [18.247766, 17.651424, 0.0]),
            ([-12.0912855, -4.3932975, -1.0], [24.182571, 8.786595, 10.127507], 314.9999917618903, [18.332768, 17.761663, 0.0]),
            ([-10.1206325, -4.471697, 10.45904], [20.241265, 8.943394, 2.0], 239.9999882666041, [13.639194, 9.874573, 0.0]),
        ],
        [6.536775217819359, 8.975165350146296, 0.0],
        2.5,
    )
    .unwrap();
    assert!((got - 8770.450497).abs() < 1e-3, "{got}");
}

/// #38534: a slot through the whole block and three more, shelled 3 with the top open. By hand,
/// layer by layer: the block less the slots is 31435.489. The hollow is the block moved in by 3
/// (49.232891 x 21.394986), from 3 up to the top, less each slot grown by 3 to every side. Its
/// area is 674.647853 up to 5.522229, 603.931473 up to 8.808202, 632.107215 up to 15.823291, and
/// 699.856006 up to the top: 1701.616 + 1984.503 + 4434.288 + 5026.596 = 13147.003. That leaves
/// 18288.486.
///
/// The slot through the block parts the hollow in two, 7748.890 and 5398.113, and both reach the
/// top. The larger was left solid, 26037.377, without a word. The shell may be refused, but never
/// so.
#[test]
fn a_shell_is_refused_where_one_of_two_hollows_under_its_open_top_is_lost() {
    let shelled = turned_slots_shelled(
        [55.232891, 27.394986, 23.00562],
        &[
            ([-11.0, -2.0, -1.0], [22.0, 4.0, 25.00562], 314.9999917618903, [33.0, 14.0, 0.0]),
            ([-3.5, -5.0, 8.522229], [7.0, 10.0, 4.301062], 300.0000139811449, [34.0, 10.0, 0.0]),
            ([-15.0, -3.0, -1.0], [30.0, 6.0, 6.808202], 300.0000139811449, [29.0, 13.0, 0.0]),
            ([-5.5, -1.0, 8.522229], [11.0, 2.0, 15.483391000000001], 180.00001984784282, [19.0, 20.0, 0.0]),
        ],
        [41.493248921499756, 14.330023483352976, 23.00562],
        3.0,
    );
    if let Ok(got) = shelled {
        assert!((got - 18288.486001).abs() < 1e-3, "{got}");
    }
}

/// #38534: four turned slots, two of them through the block, shelled 3 with the top open. By
/// hand, layer by layer: the block less the slots is 11389.652. The hollow is the block moved in
/// by 3, from 3 up to the top, less each slot grown by 3 to every side. Its area is 143.012962 up
/// to 11.234669, 156.134352 up to 12.805489, and 282.415707 up to the top at 14.111917:
/// 1177.664 + 245.259 + 368.956 = 1791.879. That leaves 9597.773.
///
/// The top opens on three pieces of it. The one that runs over the last slot, only 1.306 high
/// there, is 825.966, and it was left solid, 10423.738, without a word: no point of the top over
/// it is two walls from every other face. The shell may be refused, but never so.
#[test]
fn a_shell_is_refused_where_a_low_hollow_under_its_open_top_is_lost() {
    let shelled = turned_slots_shelled(
        [33.97072586547241, 28.871672695645316, 14.111916754516818],
        &[
            (
                [-3.5997348826791744, -2.041187513995889, -1.0],
                [7.199469765358349, 4.082375027991778, 9.234669066660059],
                243.55226584668665,
                [12.495929203540548, 13.731182338773571, 0.0],
            ),
            (
                [-5.521671197702197, -3.004737183067453, -1.0],
                [11.043342395404395, 6.009474366134906, 16.11191675451682],
                228.5149201085385,
                [19.86926579560308, 8.194701288545435, 0.0],
            ),
            (
                [-4.150970706348954, -3.595368406443399, -1.0],
                [8.301941412697907, 7.190736812886798, 16.11191675451682],
                63.66029703261921,
                [11.397378299688112, 17.038371323237385, 0.0],
            ),
            (
                [-6.573782173701074, -5.132987627357164, 5.088648815056742],
                [13.147564347402149, 10.265975254714329, 4.716840501191894],
                89.41835999121487,
                [21.115030502642988, 17.149966409014844, 0.0],
            ),
        ],
        [11.935341718654168, 24.357862008594232, 14.111916754516818],
        3.0,
    );
    if let Ok(got) = shelled {
        assert!((got - 9597.772632).abs() < 1e-3, "{got}");
    }
}

/// #38534: a tilted slot through a block and two more cut into its top, tilted by 14.03 and 14.7
/// degrees and turned 18.113 degrees to each other, shelled 2 with the top open. The block less the
/// slots is 18693.093. The hollow is the block moved in by 2, from 2 up to the top, less each slot
/// grown by 2 to every side, its area layer by layer that of the rectangle less the three slots'
/// polygons there: 9743.530, which leaves 8949.562.
///
/// The hollow opens on most of the top, and nearly all of it was left solid, 18668.8, without a word.
/// Two sides of the last two slots run nearly along each other, so the corner between a leaning side
/// and the next one reaches far, and every point across the slot was taken for a part of that corner.
/// The shell may be refused, but never so.
#[test]
fn a_shell_is_refused_where_the_hollow_beside_leaning_slots_under_its_open_top_is_lost() {
    let mut s = crate::session();
    run(
        &mut s,
        "solid.box",
        json!({"corner": [0, 0, 0], "length": 38.089039, "width": 25.805363, "height": 21.394711, "operation": "new", "body_name": "P"}),
    );
    for (name, corner, [l, w, h], tilt, turn, to) in [
        ("S0", [-3.114057, -2.750972, -1.0], [6.228114, 5.501944, 23.394711], -6.03, 150.0, [8.180547, 6.364941, 0.0]),
        ("S1", [-14.527445, -1.830643, 14.908424], [29.05489, 3.661286, 42.789422], 14.03, 105.0, [13.512417, 15.470727, 0.0]),
        ("S2", [-11.511394, -3.573809, 15.049145], [23.022787, 7.147617, 42.789422], 14.7, 123.113, [19.250324, 12.84932, 0.0]),
    ] {
        run(&mut s, "solid.box", json!({"corner": corner, "length": l, "width": w, "height": h, "operation": "new", "body_name": name}));
        run(&mut s, "solid.move", json!({"bodies": [name], "origin": [0, 0, 0], "axis": [1, 0, 0], "angle": tilt}));
        run(&mut s, "solid.move", json!({"bodies": [name], "origin": [0, 0, 0], "axis": [0, 0, 1], "angle": turn, "translate": to}));
        run(&mut s, "solid.combine", json!({"target": "P", "tools": [name], "operation": "cut"}));
    }
    let block = volume(&s);
    assert!((block - 18693.093).abs() < 1e-2, "{block}");
    if s.execute("solid.shell", &json!({"faces": [[35.162807, 3.159342, 21.394711]], "thickness": 2.0, "body": "P"})).is_ok() {
        sound(&s);
        let got = volume(&s);
        assert!((got - 8949.5625).abs() < 1e-2, "{got}");
    }
}

/// The block of acid-3's stage 6 (solidcore#3361): 80 × 60 × 30 with a Ø4.917 bore 20 deep at the
/// top's centre, tapped with a modelled M6 × 1 thread down 15 (`thread`), and a Ø3 notch cut 4
/// deep into the top front edge 0.00001 clear of the left face (`notch`), closed-shelled 1.2 mm
/// inward: the volume of the walls.
fn acid_3_block_shell(thread: bool, notch: bool) -> f64 {
    let what = format!("thread {thread}, notch {notch}");
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 80, "width": 60, "height": 30, "corner": [0, 0, 0], "body_name": "Part"}));
    run(&mut s, "solid.cylinder", json!({"radius": 2.4585, "height": 20, "base": [40, 30, 10], "operation": "cut", "targets": ["Part"]}));
    if thread {
        run(&mut s, "solid.thread", json!({"face": [42.4585, 30, 25], "designation": "M6x1", "modeled": true, "length": 15}));
    }
    if notch {
        run(&mut s, "solid.cylinder", json!({"radius": 1.5, "height": 6, "base": [1.50001, 0, 26], "operation": "cut", "targets": ["Part"]}));
    }
    run(&mut s, "solid.shell", json!({"faces": [], "thickness": 1.2, "direction": "inside", "body": "Part"}));
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{what}: {errors:?}");
    let st = s.model.state();
    assert_eq!(st.bodies.len(), 1, "{what}: one body");
    assert_eq!(st.bodies[0].body.shell_count(), 2, "{what}: the outside and the cavity");
    assert!(st.bodies[0].body.validity().is_empty(), "{what}: {:?}", st.bodies[0].body.validity());
    volume(&s)
}

/// solidcore#3361: the tapped block of acid-3 shells, with and without the notch. Before, the
/// thread was refused after minutes ("an edge of its offset closes to nothing"): the 1.2 mm wall
/// uses up every tooth (from 0.758 mm on), yet each tooth's inset was offset and closed. The
/// notch's wall is split at its cylinder's seam, which the shell's retry joins; that retry turned
/// the seams of the thread's roots too, and with the notch the shell ran past five minutes. The
/// notch is far from the thread, so it takes as much off the tapped block's shell as off the
/// plain bored block's.
#[test]
fn a_closed_shell_of_a_tapped_block_with_a_notch_at_a_corner_builds() {
    let plain = acid_3_block_shell(false, false);
    let plain_notched = acid_3_block_shell(false, true);
    let tapped = acid_3_block_shell(true, false);
    let tapped_notched = acid_3_block_shell(true, true);
    let (got, want) = (tapped_notched - tapped, plain_notched - plain);
    assert!(want < -1.0, "the notch {want}");
    assert!((got - want).abs() < 1e-9 * tapped, "the notch takes {got} off the tapped block's shell, {want} off the bored block's");
}

/// solidcore#3361 review: a bracket's upper arm tapped M8 × 1.25 (root R = 4) over a Ø6.974
/// clearance hole through its lower arm, closed-shelled 1.031 mm inward. The cavity round the
/// clearance hole stops at r + t, r = 3.487; the filling's hole of radius R ran on through the
/// lower arm and stopped it at R + t, π((R + t)² − (r + t)²) · 4.031 = 62.035 mm³ short.
#[test]
fn a_closed_shell_of_a_tapped_bracket_stops_at_the_clearance_hole() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 30.87, "width": 30.87, "height": 17.946, "corner": [0, 0, 0], "body_name": "P"}));
    run(
        &mut s,
        "solid.box",
        json!({"length": 25.715, "width": 32.87, "height": 4.093, "corner": [5.155, -1, 6.093], "operation": "cut", "targets": ["P"]}),
    );
    run(&mut s, "solid.cylinder", json!({"radius": 3.487, "height": 8.093, "base": [15.435, 15.435, -1], "operation": "cut", "targets": ["P"]}));
    run(&mut s, "solid.cylinder", json!({"radius": 3.3235, "height": 9.26, "base": [15.435, 15.435, 9.686], "operation": "cut", "targets": ["P"]}));
    run(&mut s, "solid.thread", json!({"face": [18.7585, 15.435, 14.066], "designation": "M8x1.25", "modeled": true}));
    let before = volume(&s);
    run(&mut s, "solid.shell", json!({"faces": [], "thickness": 1.031, "direction": "inside", "body": "P"}));
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{errors:?}");
    let st = s.model.state();
    assert_eq!(st.bodies.len(), 1, "one body");
    assert_eq!(st.bodies[0].body.shell_count(), 2, "the outside and the cavity");
    assert!(st.bodies[0].body.validity().is_empty(), "{:?}", st.bodies[0].body.validity());
    let cavity = before - volume(&s);
    assert!((cavity - 7910.952).abs() < 1e-3, "the cavity {cavity}, want 7910.952");
}

/// A 40 mm cube with a blind Ø8.376 bore 30 deep from the top, tapped M10 × 1.5 for `length`
/// from the top and closed-shelled 2.196 mm inward: what the shell takes off.
fn blind_m10_shell(length: f64) -> f64 {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 40, "corner": [0, 0, 0], "body_name": "P"}));
    run(&mut s, "solid.cylinder", json!({"radius": 4.188, "height": 31, "base": [20, 20, 10], "operation": "cut", "targets": ["P"]}));
    run(&mut s, "solid.thread", json!({"face": [24.188, 20, 37], "designation": "M10x1.5", "modeled": true, "length": length}));
    let before = volume(&s);
    run(&mut s, "solid.shell", json!({"faces": [], "thickness": 2.196, "direction": "inside", "body": "P"}));
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "length {length}: {errors:?}");
    let st = s.model.state();
    assert_eq!(st.bodies[0].body.shell_count(), 2, "length {length}: the outside and the cavity");
    assert!(st.bodies[0].body.validity().is_empty(), "length {length}: {:?}", st.bodies[0].body.validity());
    before - volume(&s)
}

/// solidcore#3361 review: a blind M10 × 1.5 tap 19.06 long, under a wall of 2.196, was refused
/// after minutes ("a face and the face beside it no longer meet at their corner"), and so were
/// 19.2 to 19.5; 18.9 and 21 built. The filled copy's root keeps the seam its merge gives it,
/// and at 19.06 that seam ran through a vertex of the lowest turn's flank: the seams' clearance
/// turned it, and the root's offset then left the corner of the end cap, that flank and the
/// root open. Each millimetre more of thread turns plain bore, whose cavity stops at r + t, into
/// consumed teeth, whose cavity stops at R + t: the shell takes π((R + t)² − (r + t)²) less off
/// for it, R = 5 and r the bore's 4.188101 as the Thread feature sets it.
#[test]
fn a_closed_shell_of_a_blind_m10_tap_builds_at_each_thread_length() {
    let (big, small) = (5.0_f64 + 2.196, 4.188_101_183_952_085_f64 + 2.196);
    let per_mm = std::f64::consts::PI * (big * big - small * small);
    let lengths = [18.9, 19.06, 19.5];
    let taken: Vec<f64> = lengths.iter().map(|&l| blind_m10_shell(l)).collect();
    for i in 1..lengths.len() {
        let got = (taken[i - 1] - taken[i]) / (lengths[i] - lengths[i - 1]);
        assert!((got - per_mm).abs() < 1e-5 * per_mm, "{} to {}: {got} mm³ less per mm, want {per_mm}", lengths[i - 1], lengths[i]);
    }
}

/// solidcore#3361 review: a 40 mm cube bored Ø4.917 through and tapped M6 × 1 (root R = 3), a
/// slot x < 29, z 14 to 26 across it that leaves the thread in two stretches, and a plate x 5 to
/// 40, z 18 to 22.5 across the slot with a plain hole of radius 2.6 on the thread's axis,
/// closed-shelled 0.85 mm inward. The filling's one hole from the lowest stretch's foot to the
/// highest's top took the plate's ring between 2.6 and R for teeth: the cavity came out
/// π((R + t)² − (r + t)²)(4.5 − 2t) = 25.686 mm³ short. Each stretch is filled by itself now.
#[test]
fn a_closed_shell_of_a_thread_in_two_stretches_keeps_the_ring_between() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 40, "corner": [0, 0, 0], "body_name": "P"}));
    run(&mut s, "solid.cylinder", json!({"radius": 2.4585, "height": 42, "base": [20, 20, -1], "operation": "cut", "targets": ["P"]}));
    run(&mut s, "solid.thread", json!({"face": [22.4585, 20, 5], "designation": "M6x1", "modeled": true}));
    run(&mut s, "solid.box", json!({"length": 30, "width": 42, "height": 12, "corner": [-1, -1, 14], "operation": "cut", "targets": ["P"]}));
    run(&mut s, "solid.box", json!({"length": 35, "width": 40, "height": 4.5, "corner": [5, 0, 18], "operation": "join", "targets": ["P"]}));
    run(&mut s, "solid.cylinder", json!({"radius": 2.6, "height": 6.5, "base": [20, 20, 17], "operation": "cut", "targets": ["P"]}));
    let before = volume(&s);
    run(&mut s, "solid.shell", json!({"faces": [], "thickness": 0.85, "direction": "inside", "body": "P"}));
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{errors:?}");
    let st = s.model.state();
    assert_eq!(st.bodies.len(), 1, "one body");
    assert_eq!(st.bodies[0].body.shell_count(), 2, "the outside and the cavity");
    assert!(st.bodies[0].body.validity().is_empty(), "{:?}", st.bodies[0].body.validity());
    let cavity = before - volume(&s);
    assert!((cavity - 42288.827).abs() < 1e-3, "the cavity {cavity}, want 42288.827");
}

/// A 40 mm cube with a blind Ø8.376 bore from `floor` up out of the top, tapped M10 × 1.5 for
/// `length` from the top and closed-shelled 2.196 mm inward: what the shell takes off.
fn blind_m10_floor_shell(length: f64, floor: f64) -> f64 {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 40, "corner": [0, 0, 0], "body_name": "P"}));
    run(&mut s, "solid.cylinder", json!({"radius": 4.188, "height": 41.0 - floor, "base": [20, 20, floor], "operation": "cut", "targets": ["P"]}));
    run(&mut s, "solid.thread", json!({"face": [24.188, 20, 37], "designation": "M10x1.5", "modeled": true, "length": length}));
    let before = volume(&s);
    run(&mut s, "solid.shell", json!({"faces": [], "thickness": 2.196, "direction": "inside", "body": "P"}));
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "length {length}, floor {floor}: {errors:?}");
    let st = s.model.state();
    assert_eq!(st.bodies[0].body.shell_count(), 2, "length {length}, floor {floor}: the outside and the cavity");
    assert!(st.bodies[0].body.validity().is_empty(), "length {length}, floor {floor}: {:?}", st.bodies[0].body.validity());
    before - volume(&s)
}

/// solidcore#3361 review: a blind M10 × 1.5 tap whose thread ends within a pitch of the bore's
/// floor was left to the plain offset (refused after minutes): the check for material inside the
/// flanks began a pitch before the thread's end, on the floor. It begins at the end cap's plane
/// now, where the filling does; and the filled copy's bore seam, where it runs through a vertex of
/// the thread's flanks, is turned clear of them: it split the lowest flank's corner with the bore,
/// whose offset meets the floor's rim there (19.06 long was refused; 19.5 built). With the floor
/// `gap` under the thread's end, a thread and a bore both `more` longer are the same part moved
/// down `more`, but for a slab of plain block under the floor that is now consumed thread: the
/// shell takes π(R + t)² · `more` less off, R = 5.
#[test]
fn a_closed_shell_of_a_blind_m10_tap_ending_near_its_floor_builds() {
    let per_mm = {
        let bore: f64 = 5.0 + 2.196;
        std::f64::consts::PI * (bore * bore)
    };
    let (length, more) = (19.06, 0.44);
    for gap in [0.3, 1.0] {
        let floor = 40.0 - length - gap;
        let short = blind_m10_floor_shell(length, floor);
        let long = blind_m10_floor_shell(length + more, floor - more);
        let got = (short - long) / more;
        assert!((got - per_mm).abs() < 1e-5 * per_mm, "floor {gap} under the thread: {got} mm³ less per mm, want {per_mm}");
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

/// A 60 × 40 × 25 block with the edges at `first` rounded `r0`, then those at `then` rounded `r1`.
fn rounded_block(first: &[[f64; 3]], r0: f64, then: &[[f64; 3]], r1: f64) -> Session {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 60.0, "width": 40.0, "height": 25.0, "corner": [0.0, 0.0, 0.0], "body_name": "A"}));
    for (edges, radius) in [(first, r0), (then, r1)] {
        if !edges.is_empty() {
            run(&mut s, "solid.fillet", json!({"edges": edges, "radius": radius, "body": "A"}));
        }
    }
    s
}

/// The four upright edges of [`rounded_block`].
const UPRIGHTS: [[f64; 3]; 4] = [[0.0, 0.0, 12.5], [60.0, 0.0, 12.5], [0.0, 40.0, 12.5], [60.0, 40.0, 12.5]];

/// The loop of eight edges round the top of [`rounded_block`], once its uprights are rounded: the
/// middles of the four straight ones, and `(x, y)` on the arc about its corner at the origin,
/// mirrored to the other three.
fn top_loop(x: f64, y: f64) -> [[f64; 3]; 8] {
    let z = 25.0;
    [[30.0, 0.0, z], [30.0, 40.0, z], [0.0, 20.0, z], [60.0, 20.0, z], [x, y, z], [x, 40.0 - y, z], [60.0 - x, y, z], [60.0 - x, 40.0 - y, z]]
}

/// What the last step says beside its result.
fn said(s: &Session) -> Option<String> {
    s.model.results.last().and_then(|r| r.warning.clone())
}

/// #30027: a round a hair larger than the wall would leave an inside round too small to build, so
/// Shell leaves that inside corner sharp. It says so, with the radius left, the least one it
/// builds (eight times the body's tolerance of 0.00001 mm) and the outer rounds. Walls 3, open at
/// the bottom, on the block with one top edge rounded, and on the crown (uprights rounded 8, then
/// the loop round the top).
///
/// Sharp inside, the first has 12 faces (6 outside, the rim, 5 inside) and the crown 27 (17, the
/// rim, 9); with the inside rounds kept, 13 and 35. A round equal to the wall is sharp inside in
/// the ordinary way, and one 0.0001 larger keeps its inside round: neither says anything.
#[test]
fn a_shell_says_which_inside_corners_it_left_sharp() {
    let one = [[30.0, 0.0, 25.0]];
    // on the arc of radius 8 about (8, 8): (8 - 4.8, 8 - 6.4)
    let loop_round_the_top = top_loop(3.2, 1.6);
    for (part, uprights, edges, sharp, kept) in [("one edge", &[][..], &one[..], 12, 13), ("crown", &UPRIGHTS[..], &loop_round_the_top[..], 27, 35)] {
        for (round, left) in [(3.0, None), (3.00001, Some("0.00001")), (3.00002, Some("0.00002")), (3.00005, Some("0.00005")), (3.0001, None)] {
            let case = format!("{part}, round {round}");
            let mut s = rounded_block(uprights, 8.0, edges, round);
            // the outer rounds: the faces nearest the edges they took the place of
            let mut rounds: Vec<usize> = {
                let body = &s.model.state().bodies[0].body;
                edges.iter().map(|&[x, y, z]| body.nearest_face(cad_values::Vec3::new(x, y, z)).unwrap().1).collect()
            };
            rounds.sort_unstable();
            rounds.dedup();
            assert_eq!(rounds.len(), edges.len(), "{case}: a round for each edge");
            run(&mut s, "solid.shell", json!({"faces": [[30.0, 20.0, 0.0]], "thickness": 3.0, "body": "A"}));
            sound(&s);
            let faces = s.model.state().bodies[0].body.face_count();
            assert_eq!(faces, if round > 3.00009 { kept } else { sharp }, "{case}");
            let want = left.map(|left| {
                let list: Vec<_> = rounds.iter().map(usize::to_string).collect();
                let word = if rounds.len() == 1 { "face" } else { "faces" };
                let why = format!("their remaining round radius ({left} mm) is below the supported limit (0.00008 mm)");
                let remedy = "Make the outer round equal to the wall, or larger than it by at least the limit.";
                format!(
                    "Some inside corners were left sharp because {why}. {remedy} Outer rounds: {word} {} of the body before the shell.",
                    list.join(", ")
                )
            });
            assert_eq!(said(&s), want, "{case}");
        }
    }
}

/// The part of #35793: uprights rounded 4 and the loop round the top 2, all thinner than the wall
/// (or as thick), so every inside round is gone in the ordinary way. The sharp cavity is what was
/// asked for, and the shell says nothing. Its faces are 5 planes and 12 rounds outside, the rim
/// and 5 planes inside.
#[test]
fn a_shell_whose_rounds_are_no_larger_than_the_wall_says_nothing() {
    for wall in [6.0, 4.0] {
        // on the arc of radius 4 about (4, 4): (4 - 2.4, 4 - 3.2)
        let mut s = rounded_block(&UPRIGHTS, 4.0, &top_loop(1.6, 0.8), 2.0);
        run(&mut s, "solid.shell", json!({"faces": [[30.0, 20.0, 0.0]], "thickness": wall, "body": "A"}));
        sound(&s);
        assert_eq!(s.model.state().bodies[0].body.face_count(), 23, "wall {wall}");
        assert_eq!(said(&s), None, "wall {wall}");
    }
}

/// A pin about Z of radius `r` and height `h` with its top edge rounded `round`. The seam of its
/// side and of the round is at 0 degrees where it is `drawn` (an extruded circle), and at about 35
/// where it is a cylinder.
fn rounded_pin(drawn: bool, r: f64, h: f64, round: f64) -> Session {
    let mut s = crate::session();
    if drawn {
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": r}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": h, "operation": "new", "body_name": "P"}));
    } else {
        run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "axis": "Z", "radius": r, "height": h, "operation": "new", "body_name": "P"}));
    }
    run(&mut s, "solid.fillet", json!({"body": "P", "edges": [[0, r, h]], "radius": round}));
    s
}

/// The middle of [`rounded_pin`]'s round at `angle` degrees.
fn on_its_round(r: f64, h: f64, round: f64, angle: f64) -> [f64; 3] {
    use cad_geom::det::DetMath;
    let up = round / 2f64.sqrt();
    let (sin, cos) = angle.to_radians().det_sin_cos();
    [(r - round + up) * cos, (r - round + up) * sin, h - round + up]
}

/// Cuts `size` from `corner` out of the body P.
fn slotted(s: &mut Session, corner: [f64; 3], size: [f64; 3]) {
    let [length, width, height] = size;
    run(s, "solid.box", json!({"corner": corner, "length": length, "width": width, "height": height, "operation": "new", "body_name": "T"}));
    run(s, "solid.combine", json!({"target": "P", "tools": ["T"], "operation": "cut"}));
}

/// `s` with the round of its pin split upright through the axis at `first` degrees, and with two
/// `cuts` at a right angle to that as well.
fn with_its_round_split(mut s: Session, [r, h, round]: [f64; 3], first: f64, cuts: u32) -> Session {
    for cut in 0..cuts {
        // The plane's normal, and the middle of the halves the first cut made: the second crosses both.
        let [x, y, _] = on_its_round(r, h, round, first + 90.0 * f64::from(cut) + 90.0);
        let halves: Vec<_> = [90.0, 270.0].iter().map(|turn| on_its_round(r, h, round, first + turn)).collect();
        // The first cut splits the whole round, which is one face or, from its seam on, two halves.
        let faces = if cut == 0 { &halves[..1] } else { &halves[..] };
        run(&mut s, "solid.split_face", json!({"body": "P", "faces": faces, "plane": {"origin": [0, 0, 0], "normal": [x, y, 0]}}));
    }
    s
}

/// The volumes of [`rounded_pin`] shelled `wall` inward: open at its whole round, and closed. The
/// round is wider than the wall, and the insides of the side wall and the lid meet inside it, so
/// both end square where the round begins: the hollow is the cylinder below the round, the core
/// below the lid and the whole ring of the round.
fn shelled_pin(r: f64, h: f64, round: f64, wall: f64) -> (f64, f64) {
    use std::f64::consts::PI;
    // What a round of radius `q` takes off the edge of a cylinder of radius `r`.
    let corner = |r: f64, q: f64| 2.0 * PI * (r * q * q * (1.0 - PI / 4.0) - q * q * q * (5.0 / 6.0 - PI / 4.0));
    let pin = PI * r * r * h - corner(r, round);
    let (inside, core) = (r - wall, r - round);
    let ring = 2.0 * PI * (core * PI * round * round / 4.0 + round * round * round / 3.0);
    let open = pin - PI * inside * inside * (h - round - wall) - PI * core * core * (round - wall) - ring;
    let closed = pin - (PI * inside * inside * (h - 2.0 * wall) - corner(inside, round - wall));
    (open, closed)
}

/// Every feature built, and the bodies hold `want` together.
#[track_caller]
fn hold_together(s: &Session, want: f64, case: &str) {
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{case}: {errors:?}");
    let got = volume(s);
    assert!((got - want).abs() < 1e-5 * want, "{case}: {got}, want {want}");
}

/// #46083: a slot across the round on a pin's top edge leaves the round in two pieces, as it is
/// parted at its seam too. Shown as one face, it opened only on the side that was picked:
/// 1290.908 and 2108.335.
///
/// By hand, summed over columns: the pin less its hollow, which keeps a wall beside and below the
/// slot and takes the ring of the round clear of it.
#[test]
fn a_shell_open_at_a_round_that_a_slot_crosses_opens_all_of_it() {
    for ([r, h, round, wall], corner, size, want) in [
        ([10.0, 14.0, 2.0, 1.0], [-12.0, -1.0, 10.0], [8.0, 2.0, 6.0], 1229.112),
        ([12.0, 16.0, 3.0, 1.2], [-16.0, -1.5, 11.0], [11.0, 3.0, 8.0], 1970.612),
    ] {
        for picked in [&[90.0][..], &[270.0], &[90.0, 270.0]] {
            let mut s = rounded_pin(true, r, h, round);
            slotted(&mut s, corner, size);
            let faces: Vec<_> = picked.iter().map(|&a| on_its_round(r, h, round, a)).collect();
            run(&mut s, "solid.shell", json!({"body": "P", "faces": faces, "thickness": wall}));
            sound(&s);
            hold_together(&s, want, &format!("radius {r}, picked at {picked:?}"));
        }
    }
}

/// #46083: a round split upright has one more piece where its seam crosses a half. With a pick on
/// each half (or quarter) that piece stayed closed, and held the lid on: the first pin, split at
/// 20.3 degrees, kept 953.627 of 940.065.
#[test]
fn a_shell_open_at_every_piece_of_a_split_round_is_the_shell_of_the_whole_round() {
    for (drawn, [r, h, round, wall], first, cuts) in [
        (false, [8.0, 10.0, 3.65, 2.11], 20.3, 0),
        (false, [8.0, 10.0, 3.65, 2.11], 20.3, 1),
        (false, [8.0, 10.0, 3.65, 2.11], 90.0, 1),
        (false, [8.0, 10.0, 3.65, 2.11], 20.3, 2),
        (true, [8.0, 10.0, 3.65, 2.11], 20.3, 1),
        (false, [4.0, 10.0, 2.5, 1.0], 0.0, 1),
        (false, [4.0, 10.0, 2.5, 1.0], 45.0, 1),
        (false, [20.0, 8.0, 3.0, 2.5], 70.0, 1),
    ] {
        let mut s = with_its_round_split(rounded_pin(drawn, r, h, round), [r, h, round], first, cuts);
        let pieces = 2 * cuts.max(1);
        let width = 360.0 / f64::from(pieces);
        let faces: Vec<_> = (0..pieces).map(|k| on_its_round(r, h, round, first + width * (f64::from(k) + 0.5))).collect();
        run(&mut s, "solid.shell", json!({"body": "P", "faces": faces, "thickness": wall}));
        let case = format!("radius {r}, round {round}, {cuts} cuts from {first}");
        hold_together(&s, shelled_pin(r, h, round, wall).0, &case);
        assert_eq!(s.model.state().bodies.len(), 2, "{case}: the cup, and the lid it no longer holds");
    }
}

/// One half or quarter of a split round opens alone, and whole: the shell is then so much of the
/// way from the closed one to the open one. So it does where a split runs along the seam, at 0
/// degrees, which cuts no edge of its own there (#45901).
#[test]
fn a_shell_open_at_one_piece_of_a_split_round_leaves_the_others_closed() {
    let [r, h, round, wall] = [10.0, 14.0, 2.0, 1.0];
    let (open, closed) = shelled_pin(r, h, round, wall);
    for (first, cuts) in [(0.0, 1), (20.0, 1), (60.0, 1), (135.0, 1), (0.0, 2), (20.0, 2)] {
        let pieces = 2 * cuts;
        let width = 360.0 / f64::from(pieces);
        for k in 0..pieces {
            let mut s = with_its_round_split(rounded_pin(true, r, h, round), [r, h, round], first, cuts);
            let at = first + width * (f64::from(k) + 0.5);
            run(&mut s, "solid.shell", json!({"body": "P", "faces": [on_its_round(r, h, round, at)], "thickness": wall}));
            let case = format!("{cuts} cuts from {first}, open at {at}");
            sound(&s);
            hold_together(&s, closed - (closed - open) / f64::from(pieces), &case);
        }
    }
}

/// Two equal rounds that do not touch: each opens alone, and both take away twice what one does.
/// A plate with two pins, both rounds split 1 mm beside their axes.
#[test]
fn a_shell_open_at_one_of_two_equal_rounds_leaves_the_other_closed() {
    let shelled = |pins: &[f64]| {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"corner": [-15, -10, 0], "length": 50, "width": 20, "height": 4, "operation": "new", "body_name": "P"}));
        for (name, x) in [("A", 0.0), ("B", 20.0)] {
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": name}));
            run(&mut s, "sketch.circle.center", json!({"center": [x, 0], "radius": 6}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"sketch": name, "distance": 12, "operation": "join", "targets": ["P"]}));
        }
        run(&mut s, "solid.fillet", json!({"body": "P", "edges": [[0, 6, 12], [20, 6, 12]], "radius": 2}));
        let on = |x: f64, side: f64| {
            let [_, y, z] = on_its_round(6.0, 12.0, 2.0, 90.0);
            [x, side * y, z]
        };
        let plane = json!({"origin": [0, 1, 0], "normal": [0, 1, 0]});
        run(&mut s, "solid.split_face", json!({"body": "P", "faces": [on(0.0, 1.0), on(20.0, 1.0)], "plane": plane}));
        let faces: Vec<_> = pins.iter().flat_map(|&x| [on(x, 1.0), on(x, -1.0)]).collect();
        run(&mut s, "solid.shell", json!({"body": "P", "faces": faces, "thickness": 1}));
        let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
        assert!(errors.is_empty(), "{pins:?}: {errors:?}");
        // The plate, and the lid of each open pin.
        assert_eq!(s.model.state().bodies.len(), 1 + pins.len(), "{pins:?}");
        volume(&s)
    };
    let (closed, one, other, both) = (shelled(&[]), shelled(&[0.0]), shelled(&[20.0]), shelled(&[0.0, 20.0]));
    assert!((one - other).abs() < 1e-5 * one, "{one} and {other}");
    assert!(one < closed - 70.0, "{one} of {closed}");
    assert!((closed - one - (one - both)).abs() < 1e-5 * one, "closed {closed}, one open {one}, both {both}");
}

/// The side of an extruded ellipse is a spline, and a slot through its whole height leaves it in
/// two pieces as well: an ellipse 20 x 14, 10 high, with a slot 2 wide up to x = -6, walls 1, kept
/// 702.253 with one side picked.
///
/// By hand: the two end plates, and 8 mm high the walls round the slot, 1 thick, 4 across its end
/// and out to the ellipse beside it.
#[test]
fn a_shell_open_at_an_ellipse_s_side_that_a_slot_cuts_through_opens_all_of_it() {
    use cad_geom::det::DetMath;
    // The area between the Y axis and the ellipse, from the X axis up to `y`.
    let beside = |y: f64| 5.0 * (y * (1.0 - y * y / 49.0).sqrt() + 7.0 * (y / 7.0).det_asin());
    let plate = std::f64::consts::PI * 70.0 - 2.0 * (beside(1.0) - 6.0);
    let want = 2.0 * plate + 8.0 * (4.0 + 2.0 * (beside(2.0) - beside(1.0) - 6.0));
    for picked in [&[7.0][..], &[-7.0], &[7.0, -7.0]] {
        let mut s = crate::session();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        run(&mut s, "sketch.ellipse", json!({"center": [0, 0], "major": [10, 0], "minor": [0, 7]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 10, "operation": "new", "body_name": "P"}));
        slotted(&mut s, [-12.0, -1.0, -1.0], [6.0, 2.0, 12.0]);
        let faces: Vec<_> = picked.iter().map(|&y| [0.0, y, 5.0]).collect();
        run(&mut s, "solid.shell", json!({"body": "P", "faces": faces, "thickness": 1}));
        sound(&s);
        hold_together(&s, want, &format!("picked at {picked:?}"));
    }
}

/// #46083: a shell to both sides opens the whole side as well. The piece that was not picked was
/// moved as a wall, and took the opened one along or stayed closed: 782.798 on the circle, 781.116
/// on the ellipse. A pin 10 high, its side cut through by a slot 2 wide up to x = -6, walls 1.
///
/// By hand: the body grown by 0.5 less the body shrunk by 0.5, both out to the side as it was.
#[test]
fn a_shell_to_both_sides_open_at_a_side_that_a_slot_cuts_through_opens_all_of_it() {
    use cad_geom::det::DetMath;
    for (half_width, sketch) in [
        (10.0, ("sketch.circle.center", json!({"center": [0, 0], "radius": 10}))),
        (7.0, ("sketch.ellipse", json!({"center": [0, 0], "major": [10, 0], "minor": [0, 7]}))),
    ] {
        // The outline less a slot `2 y` wide, from x = `end` out to it.
        let section = |y: f64, end: f64| {
            let turn: f64 = y / half_width;
            std::f64::consts::PI * 10.0 * half_width - 10.0 * (y * (1.0 - turn * turn).sqrt() + half_width * turn.det_asin()) - 2.0 * y * end
        };
        let want = 11.0 * section(0.5, -6.5) - 9.0 * section(1.5, -5.5);
        for picked in [&[half_width][..], &[-half_width], &[half_width, -half_width]] {
            let mut s = crate::session();
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
            run(&mut s, sketch.0, sketch.1.clone());
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 10, "operation": "new", "body_name": "P"}));
            slotted(&mut s, [-12.0, -1.0, -1.0], [6.0, 2.0, 12.0]);
            let faces: Vec<_> = picked.iter().map(|&y| [0.0, y, 5.0]).collect();
            run(&mut s, "solid.shell", json!({"body": "P", "faces": faces, "thickness": 1, "direction": "both"}));
            sound(&s);
            hold_together(&s, want, &format!("{}, picked at {picked:?}", sketch.0));
        }
    }
}

/// #46083: one pick takes the whole of a round that a slot crosses in Offset Face too, which was
/// refused. Delete Face and a pattern of faces took the other side along by themselves, and still
/// make the same.
#[test]
fn one_pick_moves_deletes_and_patterns_the_whole_of_a_round_that_a_slot_crosses() {
    use cad_geom::det::DetMath;
    let pin = || {
        let mut s = rounded_pin(true, 10.0, 14.0, 2.0);
        slotted(&mut s, [-12.0, -1.0, 10.0], [8.0, 2.0, 6.0]);
        s
    };
    // Moved 0.3 out it is a round of 1.7, which takes 13.560 less off the edge beside the slot
    // (summed over columns) than the round of 2 does.
    let before = volume(&pin());
    for picked in [&[90.0][..], &[270.0], &[90.0, 270.0]] {
        let faces: Vec<_> = picked.iter().map(|&a| on_its_round(10.0, 14.0, 2.0, a)).collect();
        let case = format!("picked at {picked:?}");
        let mut s = pin();
        run(&mut s, "solid.offset_face", json!({"body": "P", "faces": faces, "distance": 0.3}));
        sound(&s);
        hold_together(&s, before + 13.560, &format!("offset, {case}"));
        // The sharp pin less the slot, 4 deep and from x = -4 out to the circle.
        let mut s = pin();
        run(&mut s, "face.delete", json!({"faces": faces}));
        sound(&s);
        let slot = (99f64.sqrt() + 100.0 * 0.1f64.det_asin()) - 8.0;
        hold_together(&s, std::f64::consts::PI * 1400.0 - 4.0 * slot, &format!("deleted, {case}"));
    }
    // A boss with a slot across its round, on a plate, all its faces copied beside it.
    let patterned = |sides: &[f64]| {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"corner": [-15, -10, 0], "length": 60, "width": 20, "height": 4, "operation": "new", "body_name": "P"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 6}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 12, "operation": "join", "targets": ["P"]}));
        run(&mut s, "solid.fillet", json!({"body": "P", "edges": [[0, 6, 12]], "radius": 2}));
        slotted(&mut s, [-7.0, -1.0, 9.0], [4.0, 2.0, 5.0]);
        let plain = volume(&s);
        let mut faces = vec![[0.0, 6.0, 7.0], [1.0, 2.0, 12.0], [-4.0, 0.0, 9.0], [-4.0, 1.0, 10.0], [-4.0, -1.0, 10.0], [-3.0, 0.0, 11.0]];
        faces.extend(sides.iter().map(|&a| on_its_round(6.0, 12.0, 2.0, a)));
        run(&mut s, "solid.pattern.rectangular", json!({"faces": faces, "body": "P", "dir1": [1, 0, 0], "count1": 2, "spacing1": 20}));
        sound(&s);
        (volume(&s) - plain, plain - 60.0 * 20.0 * 4.0)
    };
    for sides in [&[90.0][..], &[270.0], &[90.0, 270.0]] {
        let (copied, boss) = patterned(sides);
        assert!((copied - boss).abs() < 1e-5 * boss, "patterned, picked at {sides:?}: {copied}, the boss is {boss}");
    }
}
