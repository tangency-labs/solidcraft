//! Deform: points turn about an axis, by more the farther along it they lie.
//!
//! A twist by a about X takes (x, y, 0) to (x, y cos a, y sin a). Over the angles used here:
//! 10 mm at 15 degrees go to (9.659258, 2.588190), at 30 to (8.660254, 5), at 45 to
//! (7.071068, 7.071068) and at 90 to (0, 10).
use crate::Session;
use crate::schema::{forms_prototype as params, output_schema_for};
use serde_json::{Value, json};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::Vec3;

fn form(s: &Session) -> &crate::forms_prototype::Form {
    s.forms_prototype.as_ref().unwrap()
}
fn undo(s: &Session) -> u64 {
    form(s).inspect()["undo"].as_u64().unwrap()
}
/// A flat sheet about the origin, `x` by `y` mm with `faces` each way.
fn sheet(x: f64, y: f64, faces: [usize; 2]) -> Session {
    let mut s = Session::default();
    let given = json!({"primitive":"plane","dimensions":[x, y, 1],"segments":[faces[0], faces[1], 1],"levels":1});
    s.execute("form.prototype.create", &given).unwrap();
    assert_eq!(form(&s).cage.points.len(), (faces[0] + 1) * (faces[1] + 1));
    s
}
/// A wing of 80 mm span along X and 20 mm chord along Y: rows of three points at x = -40, -20, 0,
/// 20 and 40.
fn wing() -> Session {
    sheet(80.0, 20.0, [4, 2])
}
fn id(s: &Session, at: [f64; 3]) -> usize {
    form(s).control_positions().iter().position(|p| near(*p, at)).unwrap_or_else(|| panic!("no point at {at:?}"))
}
fn near(point: Vec3, at: [f64; 3]) -> bool {
    point.dist(at.into()) < 1e-6
}
fn deform(s: &mut Session, given: Value) -> Value {
    s.execute("form.prototype.deform", &given).unwrap()
}
/// The refusal of `given`, which leaves the Form, its history and what a recovery would save alone.
fn refusal(s: &mut Session, given: Value) -> String {
    let state = |s: &Session| {
        let draft = crate::forms_prototype::draft::Draft::capture(form(s), false).encode().unwrap();
        (form(s).inspect(), form(s).definition(), form(s).history_available(), draft)
    };
    let before = state(s);
    let refused = s.execute("form.prototype.deform", &given).unwrap_err().to_string();
    assert!(state(s) == before, "{given} was refused and changed the Form");
    refused
}
/// Where a twist about X that reaches `angle` degrees at x = `to`, from x = 0, puts a point: worked
/// out from the angle itself, `to` past 0.
fn twisted(p: Vec3, to: f64, angle: f64) -> [f64; 3] {
    let (sin, cos) = cad_geom::det::sin_cos((angle * (p.x / to).clamp(0.0, 1.0)).to_radians());
    [p.x, p.y * cos - p.z * sin, p.y * sin + p.z * cos]
}

/// Washout is the whole angle, reached at the tip: 30 degrees from the middle to the right tip are
/// 15 degrees half way out, and both tips turn the same way.
#[test]
fn washout_from_the_middle_to_one_tip_turns_both_tips_alike_in_one_undo_step() {
    let mut s = wing();
    s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
    let (steps, flat) = (undo(&s), form(&s).control_positions());
    let at = |x: f64, y: f64| flat.iter().position(|p| near(*p, [x, y, 0.0])).unwrap();
    let reply = deform(&mut s, json!({"type":"twist","axis":0,"from":0,"to":40,"angle":30}));
    let now = form(&s).control_positions();
    for (x, y, turned) in [
        (40.0, 10.0, [40.0, 8.660254038, 5.0]),
        (-40.0, 10.0, [-40.0, 8.660254038, 5.0]),
        (-40.0, -10.0, [-40.0, -8.660254038, -5.0]),
        (-20.0, 10.0, [-20.0, 9.659258263, 2.588190451]),
        (0.0, 10.0, [0.0, 10.0, 0.0]),
        (40.0, 0.0, [40.0, 0.0, 0.0]),
    ] {
        assert!(near(now[at(x, y)], turned), "({x}, {y}) went to {:?}", now[at(x, y)]);
    }
    // Two rows of two points a side; the points on the axis and in the middle stay.
    assert_eq!(reply["deform"], json!({"from":0.0,"to":40.0,"moved":8,"held":0,"edge_turn":15.0,"passing_held":0}));
    let schema = output_schema_for::<params::Reply>();
    assert!(crate::schema::tests::conforms(schema.as_value(), schema.as_value(), &reply), "{reply}");
    form(&s).symmetry.as_ref().unwrap().validate_reflection(&form(&s).cage).unwrap();
    assert_eq!(undo(&s), steps + 1);
    s.execute("form.prototype.undo", &json!({})).unwrap();
    assert_eq!(form(&s).control_positions(), flat);
    s.execute("form.prototype.redo", &json!({})).unwrap();
    assert_eq!(form(&s).control_positions(), now);
}

#[test]
fn an_omitted_range_is_that_of_the_points_and_starts_at_a_mirror_across_the_axis() {
    let mut s = wing();
    let reply = deform(&mut s, json!({"type":"twist","axis":0,"angle":60}));
    assert_eq!([&reply["deform"]["from"], &reply["deform"]["to"]], [-40.0, 40.0]);
    // A quarter of 60 degrees at x = -20, half in the middle, all at the right tip.
    let now = form(&s).control_positions();
    let turned = |x: f64, y: f64, z: f64| now.iter().any(|p| near(*p, [x, y, z]));
    assert!(turned(-40.0, 10.0, 0.0) && turned(-20.0, 9.659258263, 2.588190451) && turned(0.0, 8.660254038, 5.0));
    assert!(turned(40.0, 5.0, 8.660254038));
    // The row at x = 20 lies at one place: the range is the wing's, and 60 degrees are 30 there.
    let mut s = wing();
    s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
    let row = [id(&s, [20.0, -10.0, 0.0]), id(&s, [20.0, 10.0, 0.0])];
    let reply = deform(&mut s, json!({"type":"twist","axis":0,"angle":60,"vertices":row}));
    // The rows beside it stay, so its edges take all 30.
    assert_eq!(reply["deform"], json!({"from":0.0,"to":40.0,"moved":4,"held":0,"edge_turn":30.0,"rows":4,"passing_held":0}));
    assert!(near(form(&s).control_positions()[row[1]], [20.0, 8.660254038, 5.0]));
}

/// The left side of a mirrored wing gives the same washout as the right one: from the middle to the
/// left tip, 30 degrees there and at the right tip. Without a mirror a row at the lower end turns by
/// all of the angle too, and the rest stays.
#[test]
fn an_omitted_range_grows_towards_the_side_that_is_selected() {
    let rows = |s: &Session, xs: &[f64]| -> Vec<usize> {
        form(s).control_positions().iter().enumerate().filter(|(_, p)| xs.contains(&p.x)).map(|(id, _)| id).collect()
    };
    for (xs, moved) in [(vec![-40.0], 4), (vec![-40.0, -20.0, 0.0], 8), (vec![40.0], 4), (vec![0.0, 20.0, 40.0], 8)] {
        let mut s = wing();
        s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
        let (tips, given) = ([id(&s, [40.0, 10.0, 0.0]), id(&s, [-40.0, 10.0, 0.0])], rows(&s, &xs));
        let to = if xs.contains(&-40.0) { -40.0 } else { 40.0 };
        let reply = deform(&mut s, json!({"type":"twist","axis":0,"angle":30,"vertices":given}));
        // Alone, the tip turns against the row that stays.
        let mut told = json!({"from":0.0,"to":to,"moved":moved,"held":0,"edge_turn":15.0,"passing_held":0});
        if xs.len() == 1 {
            (told["edge_turn"], told["rows"]) = (json!(30.0), json!(2));
        }
        assert_eq!(reply["deform"], told, "{xs:?}");
        let now = form(&s).control_positions();
        assert!(near(now[tips[0]], [40.0, 8.660254038, 5.0]) && near(now[tips[1]], [-40.0, 8.660254038, 5.0]), "{xs:?}: {now:?}");
    }
    let mut s = wing();
    let (tip, given) = (id(&s, [-40.0, 10.0, 0.0]), rows(&s, &[-40.0]));
    let reply = deform(&mut s, json!({"type":"twist","axis":0,"angle":30,"vertices":given}));
    assert_eq!(reply["deform"], json!({"from":40.0,"to":-40.0,"moved":2,"held":0,"edge_turn":30.0,"rows":2,"passing_held":0}));
    assert!(near(form(&s).control_positions()[tip], [-40.0, 8.660254038, 5.0]));
}

/// The surface of a closed Form ends inside its cage. A corner of a box of 80 by 20 by 20 mm in 4 by
/// 1 by 1 faces has three edge neighbours and three face neighbours: its surface point lies at
/// (9 * 40 + 4 * (20 + 40 + 40) + (20 + 20 + 40)) / 24 = 35 mm and at
/// (9 * 10 + 4 * (10 + 10 - 10) + (10 - 10 - 10)) / 24 = 5 mm in y and z. All of 3 degrees take
/// (5, 5) to (4.731467893, 5.254827455).
#[test]
fn surface_points_have_their_own_range_and_turn_by_the_whole_angle() {
    let mut s = Session::default();
    s.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[80,20,20],"segments":[4,1,1],"levels":1})).unwrap();
    s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
    let corner = id(&s, [40.0, 10.0, 10.0]);
    assert!(near(form(&s).surface.vertices[corner], [35.0, 5.0, 5.0]), "{:?}", form(&s).surface.vertices[corner]);
    for (surface, end) in [(false, 40.0), (true, 35.0)] {
        let [from, to] = super::deform_stretch(&s, Some(0), None, &[], surface).unwrap();
        assert!(from.abs() < 1e-9 && (to - end).abs() < 1e-9, "{from} {to}");
    }
    let reply = deform(&mut s, json!({"type":"twist","axis":0,"angle":3,"points":"surface"}));
    assert!((reply["deform"]["to"].as_f64().unwrap() - 35.0).abs() < 1e-9);
    let tip = form(&s).surface.vertices[corner];
    assert!(near(tip, [35.0, 4.731467893, 5.254827455]), "{tip:?}");
}

#[test]
fn a_selection_moves_alone_and_takes_its_mirror_partners_along() {
    for mirrored in [false, true] {
        let mut s = wing();
        if mirrored {
            s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
        }
        let flat = form(&s).control_positions();
        let (tip, other) = (id(&s, [40.0, 10.0, 0.0]), id(&s, [-40.0, 10.0, 0.0]));
        deform(&mut s, json!({"type":"twist","axis":0,"from":0,"to":40,"angle":60,"vertices":[tip]}));
        let now = form(&s).control_positions();
        assert!(near(now[tip], [40.0, 5.0, 8.660254038]), "{:?}", now[tip]);
        assert!(near(now[other], if mirrored { [-40.0, 5.0, 8.660254038] } else { [-40.0, 10.0, 0.0] }), "{:?}", now[other]);
        assert!((0..15).filter(|i| ![tip, other].contains(i)).all(|i| now[i] == flat[i]));
    }
}

/// A wing mirrored tip to tip but twisted from one tip to the other turns the rows at x = 20 and
/// -20 by 3/4 and 1/4 of the angle; a fuselage mirrored left and right along the axis turns its
/// sides against their images, and a point of its middle would leave the plane.
#[test]
fn a_twist_that_the_mirror_cannot_follow_is_refused() {
    let copies = "this breaks the Form's symmetry: a point and its partner would move to places that do not match";
    let fixed = "this breaks the Form's symmetry: a point on the mirror plane or axis would leave it";
    let mut s = wing();
    s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
    // Also where an edge would collapse: no smaller angle helps.
    for angle in [30, 400] {
        let refused = refusal(&mut s, json!({"type":"twist","axis":0,"from":-40,"to":40,"angle":angle}));
        assert!(refused.starts_with(copies), "{refused}");
    }
    s.execute("form.prototype.symmetry", &json!({"axis":1})).unwrap();
    let refused = refusal(&mut s, json!({"type":"twist","axis":0,"from":0,"to":40,"angle":30}));
    assert!(refused.starts_with(copies), "{refused}");
    // About a line 10 mm below, the middle of the tip would swing out to the side.
    let middle = id(&s, [40.0, 0.0, 0.0]);
    let below = json!({"origin":[0, 0, -10],"dir":[1, 0, 0]});
    let refused = refusal(&mut s, json!({"type":"twist","line":below,"from":0,"to":40,"angle":30,"vertices":[middle]}));
    assert!(refused.starts_with(fixed), "{refused}");
    // One side alone is an edit like a drag: the other side is its image, turned the other way.
    let (right, left) = (id(&s, [40.0, 10.0, 0.0]), id(&s, [40.0, -10.0, 0.0]));
    deform(&mut s, json!({"type":"twist","axis":0,"from":0,"to":40,"angle":30,"vertices":[right]}));
    let now = form(&s).control_positions();
    assert!(near(now[right], [40.0, 8.660254038, 5.0]) && near(now[left], [40.0, -8.660254038, 5.0]), "{:?} {:?}", now[right], now[left]);
}

/// Eight copies around Z, 20 and 12 mm out, at z = -15 and 15: 30 degrees over the height turn the
/// upper rings, (20, 0, 15) to (17.320508, 10, 15), and half the size takes that point to (10, 0, 15).
/// About X, and in a bend, the copies would part.
#[test]
fn a_circular_form_twists_and_tapers_about_its_own_axis_only() {
    let mut s = Session::default();
    let tube = json!({"primitive":"tube","dimensions":[40,40,30],"radii":[20,12],"segments":[2,2,1],"levels":1});
    s.execute("form.prototype.create", &tube).unwrap();
    s.execute("form.prototype.make_circular", &json!({"axis":2,"sectors":8})).unwrap();
    let (upper, lower) = (id(&s, [20.0, 0.0, 15.0]), id(&s, [20.0, 0.0, -15.0]));
    for (given, other) in [
        (json!({"type":"twist","axis":0,"angle":30}), "another axis or range,"),
        (json!({"type":"taper","axis":0,"scale":0.5}), "another axis or range,"),
        (json!({"type":"bend","axis":2,"direction":0,"angle":30}), "another axis, direction or range,"),
    ] {
        let refused = refusal(&mut s, given);
        assert!(refused.starts_with("this breaks the Form's symmetry") && refused.contains(other), "{refused}");
    }
    for (given, to) in
        [(json!({"type":"twist","axis":2,"angle":30}), [17.320508076, 10.0, 15.0]), (json!({"type":"taper","axis":2,"scale":0.5}), [10.0, 0.0, 15.0])]
    {
        deform(&mut s, given);
        let now = form(&s).control_positions();
        assert!(near(now[upper], to) && near(now[lower], [20.0, 0.0, -15.0]), "{:?} {:?}", now[upper], now[lower]);
        form(&s).symmetry.as_ref().unwrap().validate_reflection(&form(&s).cage).unwrap();
        s.execute("form.prototype.undo", &json!({})).unwrap();
    }
}

/// The guide inside a 3 by 3 Form Surface grid on a face of 10 by 10 mm stands 1 mm above the axis
/// (z up), at the end of the stretch: 60 degrees about X take it to -sin 60 in y and half a millimetre
/// down, half the size too. 60 degrees over 5 mm bend with r = 15 / π = 4.774648 mm: to
/// -5 + (r - 1) sin 60 along and r - (r - 1) cos 60 up from the axis.
#[test]
fn the_rim_of_a_form_surface_stays() {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length":10,"width":10,"height":2,"body_name":"Support","operation":"new"})).unwrap();
    let base = s.model.state().bodies[0].body.clone();
    let top = (0..base.face_count()).find(|&i| base.planar_face(i).is_some_and(|p| p.normal().z > 0.99)).unwrap();
    s.execute("form.surface", &json!({"body":"Support","face":top})).unwrap();
    let flat = form(&s).control_positions();
    let inside = flat[4];
    let line = json!({"origin":[inside.x, inside.y, inside.z - 1.0],"dir":[1, 0, 0]});
    for (mut given, by) in [
        (json!({"type":"twist","angle":60}), [0.0, -0.866025404, -0.5]),
        (json!({"type":"bend","angle":60,"direction":2}), [-1.731059, 0.0, 1.887324]),
        (json!({"type":"taper","scale":0.5}), [0.0, 0.0, -0.5]),
    ] {
        (given["line"], given["from"], given["to"]) = (line.clone(), json!(-5), json!(0));
        for points in ["control", "surface"] {
            given["points"] = json!(points);
            let reply = deform(&mut s, given.clone());
            let now = form(&s).control_positions();
            assert!(near(now[4], (inside + Vec3::from(by)).into()), "{given}: {:?}", now[4]);
            assert!((0..9).filter(|&i| i != 4).all(|i| now[i] == flat[i]));
            assert_eq!(reply["deform"]["moved"], 1);
            s.execute("form.prototype.undo", &json!({})).unwrap();
        }
    }
    let refused = refusal(&mut s, json!({"type":"twist","line":line,"from":-5,"to":0,"angle":60,"vertices":[0, 1, 2]}));
    assert!(refused.starts_with("nothing moves: "), "{refused}");
    // Nothing is solved for on a Form Surface, so the refusal does not advise control points.
    let refused = refusal(&mut s, json!({"type":"taper","line":line,"from":-5,"to":0,"scale":1e6,"points":"surface"}));
    assert!(refused.ends_with("within 100000 mm of the Form's origin"), "{refused}");
}

/// The corner face at x and y from 10 to 20 refined: its points move finer ones along, so the
/// points before the stretch are held by the solve. The stretch starts at x = 15, inside that face,
/// whose nearer half stays. A bend by 60 degrees to x = 20 has a radius of 15 / π.
#[test]
fn every_point_of_a_refined_form_lands_on_the_change() {
    let bent = |p: Vec3| {
        let (radius, share) = (15.0 / std::f64::consts::PI, (p.x / 5.0).clamp(0.0, 1.0));
        let (sin, cos) = cad_geom::det::sin_cos((60.0 * share).to_radians());
        let past = (p.x - 5.0).max(0.0);
        [p.x.min(0.0) + radius * sin + past * cos, p.y, radius * (1.0 - cos) + past * sin]
    };
    for (kind, points) in [("twist", "control"), ("twist", "surface"), ("bend", "control")] {
        let mut s = sheet(40.0, 40.0, [4, 4]);
        let corners = [id(&s, [10.0, 10.0, 0.0]), id(&s, [20.0, 20.0, 0.0])];
        let face = form(&s).logical.faces.iter().position(|face| corners.iter().all(|id| face.contains(id))).unwrap();
        s.execute("form.prototype.refine", &json!({"faces":[face]})).unwrap();
        let steps = undo(&s);
        let shown = |s: &Session| if points == "control" { form(s).control_positions() } else { form(s).surface.vertices.clone() };
        let flat = shown(&s);
        let mut given = json!({"type":kind,"line":{"origin":[15, 0, 0],"dir":[1, 0, 0]},"from":0,"to":5,"angle":60,"points":points});
        if kind == "bend" {
            given["direction"] = json!(2);
        }
        deform(&mut s, given);
        let now = shown(&s);
        let ids: Vec<usize> = (0..flat.len()).filter(|&i| form(&s).selectable_control(i)).collect();
        assert_eq!(ids.len(), 30);
        for i in ids {
            let from = flat[i] - Vec3::X * 15.0;
            let [x, y, z] = if kind == "bend" { bent(from) } else { twisted(from, 5.0, 60.0) };
            assert!(near(now[i], [x + 15.0, y, z]), "{kind} {points}: {:?} went to {:?}", flat[i], now[i]);
        }
        assert_eq!(undo(&s), steps + 1);
    }
}

/// A wall drawn up from a side of a hole in a refined sheet: the two points of its upper rim are the
/// Form's to work out. They are left out of a twist or a taper of the whole Form, and alone nothing moves.
#[test]
fn the_rim_of_a_trim_wall_is_left_out() {
    let mut s = Session::default();
    s.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[20,20,1],"segments":[4,4,1],"levels":1})).unwrap();
    s.execute("form.prototype.refine", &json!({"faces":[5],"counts":[2,2]})).unwrap();
    let hole = form(&s).logical.faces[16].clone();
    s.execute("form.prototype.topology", &json!({"tool":"delete_faces","faces":[16]})).unwrap();
    let hierarchy = form(&s).hierarchy.as_ref().unwrap();
    let sides = hole.iter().zip(hole.iter().cycle().skip(1));
    let side = sides.filter_map(|(&a, &b)| hierarchy.trim_attachments(&[[a, b]]).ok()).flatten().find(|t| t.root == 5).map(|t| t.edge).unwrap();
    s.execute("form.prototype.extrude_drag", &json!({"edges":[side],"displacement":[0,0,2]})).unwrap();
    let wall = form(&s).cage.points.len();
    assert!(form(&s).selectable_control(wall) && form(&s).selectable_control(wall + 1));
    let flat = form(&s).control_positions();
    let corner = flat.iter().take(wall).position(|p| near(*p, [9.375, 9.375, 0.0])).unwrap();
    for (given, to) in [
        (json!({"type":"twist","axis":0,"from":-20,"to":-15,"angle":30}), [9.375, 8.118988160, 4.6875]),
        (json!({"type":"taper","axis":0,"from":-20,"to":-15,"scale":0.5}), [9.375, 4.6875, 0.0]),
    ] {
        let mut rim = given.clone();
        rim["vertices"] = json!([wall, wall + 1]);
        let refused = refusal(&mut s, rim);
        assert!(refused.starts_with("nothing moves: "), "{refused}");
        deform(&mut s, given);
        let now = form(&s).control_positions();
        assert!(near(now[corner], to), "{:?}", now[corner]);
        s.execute("form.prototype.undo", &json!({})).unwrap();
    }
}

/// Match puts the rim back on its support at Finish, whatever Deform did to it.
#[test]
fn a_matched_form_is_refused() {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"corner":[-2,-3,-1],"length":4,"width":6,"height":1,"body_name":"Support","operation":"new"})).unwrap();
    let body = s.model.state().body("Support").unwrap().body.clone();
    let top = (0..body.face_count()).find(|&i| body.planar_face(i).is_some_and(|plane| plane.normal().z > 0.99)).unwrap();
    s.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[4,6,1],"segments":[2,2,1],"levels":1})).unwrap();
    let rim = form(&s).cage.boundary_loops().unwrap().remove(0);
    s.execute("form.prototype.match", &json!({"body":"Support","face":top,"edge":[rim[0], rim[1]],"order":0,"tolerance":0.01})).unwrap();
    assert_eq!(refusal(&mut s, json!({"type":"twist","axis":0,"angle":30})), "detach Match before Deform");
}

/// 289 points are more than the 256 a surface edit solves at once: the 8 columns past the middle
/// have 16 points each off the axis, 128, and the other 161 stay.
#[test]
fn too_many_points_to_solve_are_refused_with_their_count() {
    let mut s = sheet(160.0, 160.0, [16, 16]);
    let refused = refusal(&mut s, json!({"type":"twist","axis":0,"from":0,"to":80,"angle":30,"points":"surface"}));
    assert!(
        refused.ends_with(
            "; 128 points would move and 161 would be held. Control points need no solve: turn Move control points on (`points`: control)"
        ),
        "{refused}"
    );
    // As control points they need no solve.
    assert_eq!(deform(&mut s, json!({"type":"twist","axis":0,"from":0,"to":80,"angle":30}))["deform"]["moved"], 128);
}

#[test]
fn a_twist_of_nothing_and_an_empty_range_are_refused() {
    let mut s = wing();
    let turns = "the angle is 0 or a whole number of turns";
    let (scale, elsewhere) = ("the scale is 1", "the points lie before From or on the axis, or the change is too small");
    for (given, why) in [
        (json!({"type":"twist","axis":0}), turns),
        (json!({"type":"twist","axis":0,"from":-60,"to":-50,"angle":720}), turns),
        (json!({"type":"taper","axis":0,"scale":1}), scale),
        (json!({"type":"bend","axis":0,"direction":2}), "the angle is 0"),
        (json!({"type":"twist","axis":0,"from":50,"to":60,"angle":30}), elsewhere),
        (json!({"type":"twist","axis":0,"from":0,"to":40,"angle":30,"vertices":[id(&s, [40.0, 0.0, 0.0])]}), elsewhere),
    ] {
        assert_eq!(refusal(&mut s, given), format!("nothing moves: {why}"));
    }
    // Numbers too large to work with, with every point past To.
    let refused = refusal(&mut s, json!({"type":"twist","axis":0,"from":-60,"to":-50,"angle":1e300}));
    assert!(refused.ends_with("Twist takes at most 1000000000 degrees either way"), "{refused}");
    let refused = refusal(&mut s, json!({"type":"taper","axis":0,"scale":1e9}));
    assert_eq!(refused, "Form points must be finite and within 100000 mm of the Form's origin");
    // The sheet has no height, so there is no range along Z either.
    for given in [json!({"type":"twist","axis":0,"from":7,"to":7,"angle":30}), json!({"type":"twist","axis":2,"angle":30})] {
        assert_eq!(refusal(&mut s, given), "From and To are the same place on the axis: give two different places");
    }
    for given in [json!({"type":"twist","angle":30}), json!({"type":"twist","axis":0,"line":"X","angle":30})] {
        assert_eq!(refusal(&mut s, given), "give exactly one of axis or line");
    }
    let refused = refusal(&mut s, json!({"type":"twist","axis":0,"angle":30,"vertices":[99]}));
    assert!(refused.contains("point 99"), "{refused}");
}

/// The wing turned by 90 degrees about Z and moved by (5, 6, 7): its own X runs along the world's
/// Y and its own Y against the world's X. Its trailing corner (40, 10, 0) stands at (-5, 46, 7), and
/// a quarter turn takes it to (40, 0, 10), shown at (5, 46, 17). A bend by it toward its own Y, with
/// r = 80 / π = 25.464791 mm, takes it to (r - 10, r, 0), shown at (5 - r, r - 4, 7).
#[test]
fn a_placed_form_twists_and_bends_about_its_own_axes_as_shown() {
    let mut s = wing();
    s.execute("form.prototype.transform", &json!({"matrix":[[0,1,0,0],[-1,0,0,0],[0,0,1,0],[5,6,7,1]]})).unwrap();
    let corner = id(&s, [-5.0, 46.0, 7.0]);
    let [from, to] = super::deform_stretch(&s, Some(0), None, &[], false).unwrap();
    assert!((from + 40.0).abs() < 1e-9 && (to - 40.0).abs() < 1e-9, "{from} {to}");
    for (given, to) in [
        (json!({"type":"twist","axis":0,"from":0,"to":40,"angle":90}), [5.0, 46.0, 17.0]),
        (json!({"type":"bend","axis":0,"direction":1,"from":0,"to":40,"angle":90}), [-20.464791, 21.464791, 7.0]),
    ] {
        deform(&mut s, given);
        let now = form(&s).control_positions()[corner];
        assert!(near(now, to), "{now:?}");
        s.execute("form.prototype.undo", &json!({})).unwrap();
    }
    // The points that stay are left out of the edit, so a placement does not round them.
    let mut s = wing();
    s.execute("form.prototype.transform", &json!({"matrix":[[0.6,0.8,0,0],[-0.8,0.6,0,0],[0,0,1,0],[0.1,0.2,0.3,1]]})).unwrap();
    let before = form(&s).cage.points.clone();
    deform(&mut s, json!({"type":"twist","axis":0,"from":0,"to":40,"angle":30}));
    assert!(before.iter().zip(&form(&s).cage.points).all(|(old, new)| old.x > 1.0 || old == new));
}

#[test]
fn the_preview_starts_from_its_source_and_applies_one_edit() {
    let mut s = wing();
    let flat = form(&s).control_positions();
    let tip = id(&s, [40.0, 10.0, 0.0]);
    s.execute("form.prototype.tool.begin", &json!({})).unwrap();
    for (angle, turned) in [(30, [40.0, 8.660254038, 5.0]), (90, [40.0, 0.0, 10.0])] {
        let given = json!({"deform":{"type":"twist","axis":0,"from":0,"to":40,"angle":angle}});
        let reply = s.execute("form.prototype.tool.preview", &given).unwrap();
        assert_eq!(reply["deform"]["moved"], 4);
        assert!(near(form(&s).control_positions()[tip], turned));
    }
    // The tip's chord now stands upright, but the range offered is that of the wing the tool
    // started from: 10 mm along Y.
    let ends = [tip, id(&s, [40.0, 0.0, 0.0])];
    assert_eq!(super::deform_stretch(&s, Some(1), None, &ends, false).unwrap(), [0.0, 10.0]);
    assert_eq!(super::deform_stretch(&s, None, Some(&json!({"origin":[0, 4, 0],"dir":[0, 1, 0]})), &ends, false).unwrap(), [-4.0, 6.0]);
    s.execute("form.prototype.tool.apply", &json!({})).unwrap();
    assert_eq!(undo(&s), 1);
    s.execute("form.prototype.undo", &json!({})).unwrap();
    assert_eq!(form(&s).control_positions(), flat);
}

/// A mirrored wing bent by 90 degrees over 40 mm, radius 80 / π = 25.464791 mm: the tips stand
/// upright at (±25.464791, y, 25.464791), half way out at 45 degrees the rows are at 18.006326 out
/// and 25.464791 - 18.006326 = 7.458465 up. A negative angle bends both down. So do the two arms of a
/// sheet that repeats twice around Z, from the hub on or with one of them selected.
#[test]
fn a_bend_lifts_both_sides_of_a_symmetric_wing() {
    let mirror = ("form.prototype.symmetry", json!({"axis":0}), 10.0);
    let arms = ("form.prototype.make_circular", json!({"axis":2,"sectors":2}), -10.0);
    for ((command, given, left), angle, up, arm) in
        [(&mirror, 90, 1.0, false), (&mirror, -90, -1.0, false), (&arms, 90, 1.0, false), (&arms, 90, 1.0, true)]
    {
        let mut s = wing();
        s.execute(command, given).unwrap();
        let ids = [[40.0, 10.0], [-40.0, *left], [20.0, 10.0], [-20.0, *left]].map(|[x, y]| id(&s, [x, y, 0.0]));
        let arm: Vec<usize> = form(&s).control_positions().iter().enumerate().filter(|(_, p)| arm && p.x > 1.0).map(|(id, _)| id).collect();
        let steps = undo(&s);
        let reply = deform(&mut s, json!({"type":"bend","axis":0,"direction":2,"from":0,"to":40,"angle":angle,"vertices":arm}));
        // Four rows of three points; the middle one stays.
        assert_eq!(reply["deform"], json!({"from":0.0,"to":40.0,"moved":12,"held":0,"edge_turn":45.0,"rows":6,"passing_held":0}));
        let now = form(&s).control_positions();
        for ((id, y), [x, z]) in ids.into_iter().zip([10.0, *left, 10.0, *left]).zip([
            [25.464791, 25.464791],
            [-25.464791, 25.464791],
            [18.006326, 7.458465],
            [-18.006326, 7.458465],
        ]) {
            assert!(near(now[id], [x, y, up * z]), "{:?}", now[id]);
        }
        assert_eq!(undo(&s), steps + 1);
    }
}

/// A fuselage mirrored left and right (y) along X: it bends up and tapers, but not to one side. The
/// range is its whole length, so 90 degrees over 80 mm have a radius of 50.929582 mm, and the end
/// (40, 10, 0) comes to -40 + 50.929582 = 10.929582 along and 50.929582 up.
#[test]
fn a_mirror_that_holds_the_axis_takes_a_taper_and_a_bend_in_its_plane() {
    let mut s = wing();
    s.execute("form.prototype.symmetry", &json!({"axis":1})).unwrap();
    let ends = [id(&s, [40.0, 10.0, 0.0]), id(&s, [40.0, -10.0, 0.0])];
    let refused = refusal(&mut s, json!({"type":"bend","axis":0,"direction":1,"angle":90}));
    assert!(refused.starts_with("this breaks the Form's symmetry") && refused.contains("another axis, direction or range,"), "{refused}");
    for (given, [x, y, z]) in [
        (json!({"type":"bend","axis":0,"direction":2,"angle":90}), [10.929582, 10.0, 50.929582]),
        (json!({"type":"taper","axis":0,"scale":0.5}), [40.0, 5.0, 0.0]),
    ] {
        deform(&mut s, given);
        let now = form(&s).control_positions();
        assert!(near(now[ends[0]], [x, y, z]) && near(now[ends[1]], [x, -y, z]), "{:?}", ends.map(|end| now[end]));
        s.execute("form.prototype.undo", &json!({})).unwrap();
    }
}

/// The box of `size` in four faces along X and one across.
fn block(size: [f64; 3]) -> Session {
    let mut s = Session::default();
    s.execute("form.prototype.create", &json!({"primitive":"box","dimensions":size,"segments":[4,1,1],"levels":1})).unwrap();
    s
}

/// A box of 80 by 60 by 60 mm reaches 30 mm to each side: over 40 mm 77 degrees have a radius of
/// 29.764 mm, and 40 / 30 of a radian are 76.394 degrees.
#[test]
fn a_bend_that_folds_the_form_is_refused_with_an_angle_that_fits() {
    let mut s = block([80.0, 60.0, 60.0]);
    let bend = |angle: f64| json!({"type":"bend","axis":0,"direction":2,"from":0,"to":40,"angle":angle});
    for sign in [1.0, -1.0] {
        // As from the panel, whose angle has been radians.
        let refused = refusal(&mut s, bend(77.0 * sign + 1e-10));
        let why = format!(
            "the Form would fold: at {} degrees an edge would run backwards. An angle of {} degrees is accepted. A longer range, another direction or moving the points beside it too may help",
            77.0 * sign,
            76.3 * sign
        );
        assert_eq!(refused, why);
        deform(&mut s, bend(76.3 * sign));
        s.execute("form.prototype.undo", &json!({})).unwrap();
    }
    // Where the accepted angle rounds down to none, none is named: 0.1 mm over 1000 mm of reach.
    let mut plate = Session::default();
    plate.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[0.1,2000,2000],"segments":[1,1,1],"levels":1})).unwrap();
    let refused = refusal(&mut plate, json!({"type":"bend","axis":0,"direction":2,"angle":1}));
    assert!(refused.ends_with("would run backwards. A longer range, another direction or moving the points beside it too may help"), "{refused}");
    // Only edges it turns count: the lower ones lie away from the centre.
    let row = |s: &Session, z: f64| [[20.0, 30.0, z], [40.0, 30.0, z], [20.0, -30.0, z], [40.0, -30.0, z]].map(|at| id(s, at));
    let (lower, upper) = (row(&s, -30.0), row(&s, 30.0));
    let mut some = bend(90.0);
    some["vertices"] = json!(upper);
    assert!(refusal(&mut s, some.clone()).starts_with("the Form would fold"));
    some["vertices"] = json!(lower);
    deform(&mut s, some.clone());
    s.execute("form.prototype.undo", &json!({})).unwrap();
    // The upper tip alone comes to the row 20 mm before it, which stays, where
    // tan(a / 2) (40 / a - 30) = 10, and the lower row at x = 20 to the tip after it, where
    // tan(a / 4) (40 / a + 30) = 20: at a = 39.741 and 71.417 degrees.
    for (given, angle, fits) in [
        ([upper[1], upper[3]], 80.0, 39.7),
        ([upper[1], upper[3]], -50.0, 0.0),
        ([upper[1], upper[3]], 50.0, 39.7),
        ([lower[0], lower[2]], 75.0, 71.4),
    ] {
        (some["vertices"], some["angle"]) = (json!(given), json!(angle));
        if fits > 0.0 {
            let refused = refusal(&mut s, some.clone());
            assert!(
                refused.starts_with(&format!(
                    "the Form would fold: at {angle} degrees an edge would run backwards. An angle of {fits} degrees is accepted. "
                )),
                "{refused}"
            );
            some["angle"] = json!(fits);
        }
        deform(&mut s, some.clone());
        s.execute("form.prototype.undo", &json!({})).unwrap();
    }
    // A frozen root where the bend begins stays there anyway: the edges from it fold as before.
    let mut s = block([80.0, 60.0, 60.0]);
    let root = [[0.0, 30.0, 30.0], [0.0, -30.0, 30.0], [0.0, 30.0, -30.0], [0.0, -30.0, -30.0]].map(|at| id(&s, at));
    s.execute("form.prototype.freeze", &json!({"vertices":root})).unwrap();
    let refused = refusal(&mut s, json!({"type":"bend","axis":0,"direction":2,"from":0,"to":20,"angle":45}));
    assert!(refused.starts_with("the Form would fold"), "{refused}");
}

/// The surface of the box of 80 by 60 by 60 mm ends at (35, 15, 15), but its cage reaches 30 mm to the
/// side: over 35 mm that folds from 66.8 degrees on. At 60 degrees, r = 33.422538 mm, the surface's
/// tip goes to (r - 15) sin 60 = 15.954386 along and r - (r - 15) cos 60 = 24.211269 up.
#[test]
fn a_bend_of_the_surface_points_folds_where_the_cage_does() {
    let mut s = block([80.0, 60.0, 60.0]);
    let corner = id(&s, [40.0, 30.0, 30.0]);
    let bend = |angle: f64| json!({"type":"bend","axis":0,"direction":2,"from":0,"to":35,"angle":angle,"points":"surface"});
    for angle in [80.0, 90.0, 100.0] {
        let refused = refusal(&mut s, bend(angle));
        assert!(refused.starts_with("the Form would fold") && refused.contains("An angle of 66.8 degrees is accepted."), "{refused}");
    }
    deform(&mut s, bend(60.0));
    let tip = form(&s).surface.vertices[corner];
    assert!(near(tip, [15.954386, 15.0, 24.211269]), "{tip:?}");
}

/// Mirrored boxes without a row in their middle: a bend turns the two ends of their long edges against
/// each other, 88 degrees at 44. Over 40 mm the radius is 52.087 mm, and 40 / 60 of a radian are
/// 38.197 degrees. Over 20 mm it is 26.044 mm: the ends come to 0.865 mm past the mirror plane, though
/// neither half of the edge runs backwards by itself. They come to it at 43.071 degrees,
/// where tan a (48 - 20 / a) = 20.
#[test]
fn an_edge_across_the_mirror_plane_folds_as_a_whole() {
    for (height, to, fits) in [(120, 40, 38.1), (96, 20, 43.0)] {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[80,60,height],"segments":[1,1,1],"levels":1})).unwrap();
        s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
        let right: Vec<usize> = form(&s).control_positions().iter().enumerate().filter(|(_, p)| p.x > 0.0).map(|(id, _)| id).collect();
        let bend = |angle: f64, ids: &[usize]| json!({"type":"bend","axis":0,"direction":2,"from":0,"to":to,"angle":angle,"vertices":ids});
        for ids in [&[][..], right.as_slice()] {
            // Where both stand against an angle, the accepted one heeds both.
            for (angle, why) in [(44.0, "the Form would fold: at 44 degrees"), (60.0, "one edge would turn by 120 degrees")] {
                let refused = refusal(&mut s, bend(angle, ids));
                assert!(refused.starts_with(why) && refused.contains(&format!("An angle of {fits} degrees is accepted.")), "{refused}");
            }
            deform(&mut s, bend(fits, ids));
            s.execute("form.prototype.undo", &json!({})).unwrap();
        }
    }
}

/// Splits the faces of `s` whose points all fit across the axis X, as Insert Edge does.
fn insert_edges(s: &mut Session, fits: impl Fn(Vec3) -> bool) {
    let points = form(s).control_positions();
    let faces = form(s).logical.faces.clone();
    // A face inserted into before is empty. The first side of a face is its axis 0.
    for (id, face) in faces.iter().enumerate().filter(|(_, face)| !face.is_empty() && face.iter().all(|&v| fits(points[v]))) {
        let across = (points[face[0]].x - points[face[1]].x).abs() < 1.0;
        s.execute("form.prototype.insert_edge", &json!({"face":id,"axis":usize::from(across)})).unwrap();
    }
}

/// The way out a notice names: 40 degrees over two rows are 20 each and ask for three. An edge inserted
/// above and below in each row makes four of 100 mm or less, 10 degrees each. Eight rows of 50 mm take
/// 12.5 of 100 degrees each, and an edge inserted in one of them leaves the others so. An inserted edge
/// brings the points nearer to the surface: those of a box 60 mm high from 30 to 22.5 mm above its
/// middle, and 60 degrees over 20 mm have a radius of 19.099 mm. The faces up there stay whole.
#[test]
fn an_inserted_edge_adds_rows_and_hides_no_fold() {
    let turn = |s: &mut Session, angle: f64| {
        let told = deform(s, json!({"type":"twist","axis":0,"from":-200,"to":200,"angle":angle}))["deform"].clone();
        s.execute("form.prototype.undo", &json!({})).unwrap();
        ((told["edge_turn"].as_f64().unwrap() * 1e6).round() / 1e6, told.get("rows").and_then(Value::as_u64))
    };
    let mut s = boxed(2, false);
    assert_eq!(turn(&mut s, 40.0), (20.0, Some(3)));
    insert_edges(&mut s, |p| p.z > 0.0);
    insert_edges(&mut s, |p| p.z < 0.0);
    assert_eq!(turn(&mut s, 40.0), (10.0, None));
    let mut s = boxed(8, false);
    insert_edges(&mut s, |p| p.z > 0.0 && (-1.0..51.0).contains(&p.x));
    assert_eq!(turn(&mut s, 100.0), (12.5, None));
    let mut s = block([80.0, 60.0, 60.0]);
    insert_edges(&mut s, |p| p.z < 0.0 && (-1.0..21.0).contains(&p.x));
    let refused = refusal(&mut s, json!({"type":"bend","axis":0,"direction":2,"from":0,"to":20,"angle":60}));
    assert!(refused.starts_with("the Form would fold") && refused.contains("An angle of 50.9 degrees is accepted."), "{refused}");
}

/// A box of 400 by 40 by 8 mm in `rows` along X, mirrored about its middle or not.
fn boxed(rows: usize, mirrored: bool) -> Session {
    let mut s = Session::default();
    s.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[400,40,8],"segments":[rows,1,1],"levels":1})).unwrap();
    if mirrored {
        s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
    }
    s
}

/// The turn one edge takes, at each threshold: above 15 degrees the reply names the rows it needs, 15
/// degrees each, and at 90 Deform refuses. A box ([`boxed`]) in `rows`, over all of it,
/// over the 1 mm from 0 on, which lies inside one edge, or mirrored about its middle, where a bend
/// turns the ends of one edge across it against each other and a twist turns them alike.
#[test]
fn an_edge_that_turns_too_far_is_told_and_then_refused() {
    let given = |kind: &str, [from, to]: [i32; 2], angle: f64| {
        let direction = (kind == "bend").then_some(1);
        json!({"type":kind,"axis":0,"from":from,"to":to,"angle":angle,"direction":direction})
    };
    let (all, sharp, half) = ([-200, 200], [0, 1], [0, 200]);
    for (kind, rows, mirrored, range, angle, turn, needed) in [
        ("twist", 2, false, all, 30.0, 15.0, None),
        ("twist", 2, false, all, 31.0, 15.5, Some(3)),
        ("bend", 2, false, all, -31.0, 15.5, Some(3)),
        ("bend", 3, false, sharp, 15.0, 15.0, None),
        ("bend", 3, false, sharp, 16.0, 16.0, Some(2)),
        ("bend", 3, false, sharp, 89.0, 89.0, Some(6)),
        ("twist", 3, false, sharp, 89.0, 89.0, Some(6)),
        ("twist", 1, true, half, 30.0, 0.0, None),
        ("bend", 1, true, half, 10.0, 20.0, Some(2)),
        ("bend", 1, true, half, 40.0, 80.0, Some(3)),
        ("bend", 2, true, half, 40.0, 40.0, Some(3)),
    ] {
        let given = given(kind, range, angle);
        let told = deform(&mut boxed(rows, mirrored), given.clone())["deform"].clone();
        let near_turn = (told["edge_turn"].as_f64().unwrap() - turn).abs() < 1e-9;
        assert!(near_turn && told.get("rows").cloned() == needed.map(|rows| json!(rows)), "{given}: {told}");
    }
    for (kind, rows, mirrored, range, angle, turn, needed, fits) in [
        ("twist", 2, false, all, 180.0, 90, 12, 179.9),
        ("twist", 2, false, all, -360.0, 180, 24, -179.9),
        ("twist", 3, false, sharp, 120.0, 120, 8, 89.9),
        // The edge from 100 to 200 takes 0.7 - 0.3 of the change, and 90 / that comes out a hair above 225.
        ("twist", 4, false, [25, 275], 250.0, 100, 17, 224.9),
        ("bend", 1, false, all, 270.0, 270, 18, 89.9),
        ("bend", 3, false, sharp, 90.0, 90, 6, 89.9),
        ("bend", 1, true, half, -90.0, 180, 6, -44.9),
    ] {
        let mut given = given(kind, range, angle);
        let mut s = boxed(rows, mirrored);
        let why = format!(
            "one edge would turn by {turn} degrees; from 90 on the Form collapses. An angle of {fits} degrees is accepted. The whole angle needs at least {needed} equally long rows of faces between From and To, all moving (Insert Edge)."
        );
        assert_eq!(refusal(&mut s, given.clone()), why);
        given["angle"] = json!(fits);
        deform(&mut s, given);
    }
    // Half a turn about Y keeps the mirror, but no smaller angle does: none is named.
    let refused = refusal(&mut boxed(4, true), json!({"type":"twist","axis":1,"angle":180}));
    assert!(refused.starts_with("this breaks the Form's symmetry: ") && !refused.contains("accepted"), "{refused}");
    let told = deform(&mut boxed(1, false), json!({"type":"taper","axis":0,"scale":0.5}))["deform"].clone();
    assert_eq!(told, json!({"from":-200.0,"to":200.0,"moved":4,"held":0,"edge_turn":0.0,"passing_held":0}));
}

/// A corner of the tip turned by a goes 20 sin(a / 2), the 10 mm of its edge at 60 degrees, and by a
/// taper to a scale k 10 (1 - k). The whole tip moves with nothing beside it that stays.
#[test]
fn a_point_that_passes_one_of_its_row_that_stays_is_counted() {
    let mut s = sheet(80.0, 20.0, [4, 2]);
    let tip = [-10.0, 0.0, 10.0].map(|y| id(&s, [40.0, y, 0.0]));
    for (ids, given, passing) in [
        (&tip[2..], json!({"type":"twist","angle":59}), 0),
        (&tip[2..], json!({"type":"twist","angle":-61}), 1),
        (&tip[2..], json!({"type":"taper","scale":1.9}), 0),
        (&tip[2..], json!({"type":"taper","scale":2.1}), 1),
        (&tip[..], json!({"type":"twist","angle":61}), 0),
    ] {
        let mut given = given;
        (given["axis"], given["from"], given["to"], given["vertices"]) = (json!(0), json!(0), json!(40), json!(ids));
        assert_eq!(deform(&mut s, given.clone())["deform"]["passing_held"], json!(passing), "{given}");
        s.execute("form.prototype.undo", &json!({})).unwrap();
    }
    // The control point goes half as far again as its surface point: 9.7 mm at 50 degrees, 11.4 at 59.
    for (angle, passing) in [(50, 0), (59, 1)] {
        let given = json!({"type":"twist","axis":0,"angle":angle,"from":0,"to":40,"vertices":tip[2..],"points":"surface"});
        assert_eq!(deform(&mut s, given)["deform"]["passing_held"], json!(passing), "{angle}");
        s.execute("form.prototype.undo", &json!({})).unwrap();
    }
    // Nor beside the partner of the point on the axis, which is selected and has nowhere to go.
    s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
    let whole = json!({"type":"twist","axis":0,"angle":61,"from":0,"to":40,"vertices":tip});
    assert_eq!(deform(&mut s, whole)["deform"]["passing_held"], json!(0));
    // But beside one whose partner is selected before From and takes nothing along: two corners of the
    // section go 2 * 21.2 sin 60 = 36.7 mm past the one that stays, on edges of 30.
    s.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[80,30,30],"segments":[1,1,1],"levels":1})).unwrap();
    s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
    let stays = id(&s, [-40.0, 15.0, 15.0]);
    let others: Vec<_> = (0..8).filter(|&id| id != stays).collect();
    let given = json!({"type":"twist","axis":0,"angle":120,"from":40,"to":20,"vertices":others});
    assert_eq!(deform(&mut s, given)["deform"]["passing_held"], json!(2));
    // One end of a row goes 21 mm on edges of 20. Alone it passes the other end, which a mirror along the
    // axis takes along.
    let mut s = sheet(80.0, 20.0, [4, 1]);
    let end = id(&s, [40.0, 10.0, 0.0]);
    let given = json!({"type":"taper","axis":0,"scale":3.1,"from":0,"to":40,"vertices":[end]});
    assert_eq!(deform(&mut s, given.clone())["deform"]["passing_held"], json!(1));
    s.execute("form.prototype.undo", &json!({})).unwrap();
    s.execute("form.prototype.symmetry", &json!({"axis":1})).unwrap();
    assert_eq!(deform(&mut s, given)["deform"]["passing_held"], json!(0));
    // On a slanted box the edges between two rows of the cage run along the axis, but not all of those
    // between the surface points: two of these pass one that stays.
    s.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[80,160,80],"segments":[2,1,1],"levels":1})).unwrap();
    let points = form(&s).control_positions();
    let slanted: Vec<_> = points.iter().map(|p| [p.x + 2.0 * p.y, p.y, p.z]).collect();
    s.execute("form.prototype.set_vertices", &json!({"vertices":(0..points.len()).collect::<Vec<_>>(),"positions":slanted})).unwrap();
    let end: Vec<_> = (0..points.len()).filter(|&id| points[id].x > 1.0).collect();
    let given = json!({"type":"taper","axis":0,"scale":3,"from":20,"to":40,"vertices":end,"points":"surface"});
    assert_eq!(deform(&mut s, given)["deform"]["passing_held"], json!(2));
}

/// A whole turn closes a sheet of eight faces to a ring, 45 degrees each: its end comes back to where
/// the range starts.
#[test]
fn a_bend_goes_up_to_a_whole_turn() {
    let mut s = sheet(80.0, 20.0, [8, 1]);
    let end = id(&s, [40.0, 10.0, 0.0]);
    let refused = refusal(&mut s, json!({"type":"bend","axis":0,"direction":2,"angle":-361}));
    assert!(refused.contains("`: Bend takes at most 360 degrees either way"), "{refused}");
    deform(&mut s, json!({"type":"bend","axis":0,"direction":2,"angle":360}));
    let now = form(&s).control_positions()[end];
    assert!(near(now, [-40.0, 10.0, 0.0]), "{now:?}");
}

#[test]
fn each_type_takes_its_own_numbers_only() {
    let mut s = wing();
    for (given, why) in [
        (json!({"type":"twist","axis":0,"angle":30,"scale":0.5}), "`scale` does not go with `type` twist"),
        (json!({"type":"twist","axis":0,"angle":30,"direction":2}), "`direction` does not go with `type` twist"),
        (json!({"type":"bend","axis":0,"angle":30,"direction":2,"scale":0.5}), "`scale` does not go with `type` bend"),
        (json!({"type":"taper","axis":0,"scale":0.5,"angle":30}), "`angle` does not go with `type` taper"),
        (json!({"type":"taper","axis":0,"scale":0.5,"direction":2}), "`direction` does not go with `type` taper"),
        (json!({"type":"bend","axis":0,"angle":30}), "Bend needs `direction`: 0, 1 or 2 for the Form's X, Y or Z axis"),
        (json!({"type":"bend","axis":0,"angle":30,"direction":0}), "Direction lies along the axis: bend toward another one"),
        (json!({"type":"taper","axis":0,"scale":0}), "Scale must be above 0"),
    ] {
        assert_eq!(refusal(&mut s, given), format!("invalid parameters for `form.prototype.deform`: {why}"));
    }
    // Along a slanted axis too, where the numbers do not come out exactly.
    s.execute("form.prototype.transform", &json!({"matrix":[[0.6,0.8,0,0],[-0.8,0.6,0,0],[0,0,1,0],[0.1,0.2,0.3,1]]})).unwrap();
    let slanted = json!({"type":"bend","line":{"origin":[0.7,0.2,0.3],"dir":[0.6,0.8,0]},"from":0,"to":10,"angle":30,"direction":0});
    let refused = refusal(&mut s, slanted);
    assert!(refused.ends_with("Direction lies along the axis: bend toward another one"), "{refused}");
}

/// With every point past To a change moves the whole Form as one, but for a frozen point: 60 degrees
/// about the axis, half the size, or a bend by 60 degrees over 10 mm, r = 30 / π = 9.549297 mm, which
/// takes x = 40 to -60 + r sin 60 + 90 cos 60 along and r (1 - cos 60) + 90 sin 60 up.
#[test]
fn a_frozen_point_stays_where_all_others_move_alike() {
    let mut s = wing();
    let (frozen, beside) = (id(&s, [40.0, 10.0, 0.0]), id(&s, [40.0, -10.0, 0.0]));
    s.execute("form.prototype.freeze", &json!({"vertices":[frozen]})).unwrap();
    // Its edge along the wing takes all of the turn. Ten points lie off the axis, one of them frozen,
    // and only the bend moves the one beside it on the axis past it.
    let told = |moved, turn: f64, passing| json!({"from":-60.0,"to":-50.0,"moved":moved,"held":1,"edge_turn":turn,"passing_held":passing});
    let turned = |moved, passing| {
        let mut told = told(moved, 60.0, passing);
        told["rows"] = json!(4);
        told
    };
    for (mut given, to, reply) in [
        (json!({"type":"twist","angle":60}), [40.0, -5.0, -8.660254038], turned(9, 0)),
        (json!({"type":"taper","scale":0.5}), [40.0, -5.0, 0.0], told(9, 0.0, 0)),
        (json!({"type":"bend","direction":2,"angle":60}), [-6.730066, -10.0, 82.716935], turned(14, 1)),
    ] {
        (given["axis"], given["from"], given["to"]) = (json!(0), json!(-60), json!(-50));
        assert_eq!(deform(&mut s, given.clone())["deform"], reply);
        let now = form(&s).control_positions();
        assert!(near(now[beside], to) && near(now[frozen], [40.0, 10.0, 0.0]), "{:?} {:?}", now[beside], now[frozen]);
        s.execute("form.prototype.undo", &json!({})).unwrap();
        given["vertices"] = json!([frozen]);
        assert!(refusal(&mut s, given).starts_with("nothing moves: frozen points"));
    }
}

/// Real sizes, finished to one valid closed solid: a wing of 1000 mm span, 180 mm chord and 20 mm
/// thickness with 3 degrees of washout, a tail boom of 400 mm, 30 mm across, bent by 15 degrees, and a
/// cowl of 120 mm, 100 mm across, tapered to 0.7. The point `at` goes `to`: the wing's trailing corner
/// turns to 90 cos 3 - 10 sin 3 along the chord and 90 sin 3 + 10 cos 3 up; the boom has the radius
/// r = 400 / (15 degrees) = 1527.887454 mm, and its point 15 mm toward the centre comes to
/// r - (r - 15) cos 15 aside and -200 + (r - 15) sin 15 along.
#[test]
fn a_wing_a_boom_and_a_cowl_finish_to_solids() {
    for (primitive, dimensions, segments, symmetry, given, at, to) in [
        ("box", [1000, 180, 20], [4, 2, 1], json!(0), json!({"type":"twist","axis":0,"angle":3}), [500.0, 90.0, 10.0], [500.0, 89.353299, 14.696531]),
        (
            "cylinder",
            [30, 30, 400],
            [1, 8, 1],
            json!(null),
            json!({"type":"bend","axis":2,"direction":0,"angle":15}),
            [15.0, 0.0, 200.0],
            [66.550390, 0.0, 191.564086],
        ),
        ("cylinder", [100, 100, 120], [1, 4, 1], json!(null), json!({"type":"taper","axis":2,"scale":0.7}), [50.0, 0.0, 60.0], [35.0, 0.0, 60.0]),
    ] {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":primitive,"dimensions":dimensions,"segments":segments,"levels":1})).unwrap();
        s.execute("form.prototype.symmetry", &json!({"axis":symmetry})).unwrap();
        let id = id(&s, at);
        deform(&mut s, given.clone());
        let now = form(&s).control_positions()[id];
        assert!(near(now, to), "{given}: {now:?}");
        s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap();
        let bodies = &s.model.state().bodies;
        assert_eq!(bodies.len(), 1);
        let body = &bodies[0].body;
        assert!(bodies[0].is_closed() && !body.is_surface() && body.validity().is_empty(), "{given}: {:?}", body.validity());
    }
}
