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
        (40.0, -10.0, [40.0, -8.660254038, -5.0]),
        (-40.0, -10.0, [-40.0, -8.660254038, -5.0]),
        (20.0, 10.0, [20.0, 9.659258263, 2.588190451]),
        (-20.0, 10.0, [-20.0, 9.659258263, 2.588190451]),
        (0.0, 10.0, [0.0, 10.0, 0.0]),
        (40.0, 0.0, [40.0, 0.0, 0.0]),
    ] {
        assert!(near(now[at(x, y)], turned), "({x}, {y}) went to {:?}", now[at(x, y)]);
    }
    // Two rows of two points a side; the points on the axis and in the middle stay.
    assert_eq!(reply["deform"], json!({"from":0.0,"to":40.0,"moved":8,"held":0}));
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
    let mut s = wing();
    s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
    let reply = deform(&mut s, json!({"type":"twist","axis":0,"angle":60}));
    assert_eq!([&reply["deform"]["from"], &reply["deform"]["to"]], [0.0, 40.0]);
    // The row at x = 20 lies at one place: the range is the wing's, and 60 degrees are 30 there.
    let mut s = wing();
    s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
    let row = [id(&s, [20.0, -10.0, 0.0]), id(&s, [20.0, 10.0, 0.0])];
    let reply = deform(&mut s, json!({"type":"twist","axis":0,"angle":60,"vertices":row}));
    assert_eq!(reply["deform"], json!({"from":0.0,"to":40.0,"moved":4,"held":0}));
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
        assert_eq!(reply["deform"], json!({"from":0.0,"to":to,"moved":moved,"held":0}), "{xs:?}");
        let now = form(&s).control_positions();
        assert!(near(now[tips[0]], [40.0, 8.660254038, 5.0]) && near(now[tips[1]], [-40.0, 8.660254038, 5.0]), "{xs:?}: {now:?}");
    }
    let mut s = wing();
    let (tip, given) = (id(&s, [-40.0, 10.0, 0.0]), rows(&s, &[-40.0]));
    let reply = deform(&mut s, json!({"type":"twist","axis":0,"angle":30,"vertices":given}));
    assert_eq!(reply["deform"], json!({"from":40.0,"to":-40.0,"moved":2,"held":0}));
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
        deform(&mut s, json!({"type":"twist","axis":0,"from":0,"to":40,"angle":90,"vertices":[tip]}));
        let now = form(&s).control_positions();
        assert!(near(now[tip], [40.0, 0.0, 10.0]), "{:?}", now[tip]);
        assert!(near(now[other], if mirrored { [-40.0, 0.0, 10.0] } else { [-40.0, 10.0, 0.0] }), "{:?}", now[other]);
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
    let refused = refusal(&mut s, json!({"type":"twist","axis":0,"from":-40,"to":40,"angle":30}));
    assert!(refused.starts_with(copies), "{refused}");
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
/// upper rings, (20, 0, 15) to (17.320508, 10, 15). About X the copies would part.
#[test]
fn a_circular_form_twists_about_its_own_axis_only() {
    let mut s = Session::default();
    let tube = json!({"primitive":"tube","dimensions":[40,40,30],"radii":[20,12],"segments":[2,2,1],"levels":1});
    s.execute("form.prototype.create", &tube).unwrap();
    s.execute("form.prototype.make_circular", &json!({"axis":2,"sectors":8})).unwrap();
    let (upper, lower) = (id(&s, [20.0, 0.0, 15.0]), id(&s, [20.0, 0.0, -15.0]));
    let refused = refusal(&mut s, json!({"type":"twist","axis":0,"angle":30}));
    assert!(refused.starts_with("this breaks the Form's symmetry"), "{refused}");
    deform(&mut s, json!({"type":"twist","axis":2,"angle":30}));
    let now = form(&s).control_positions();
    assert!(near(now[upper], [17.320508076, 10.0, 15.0]), "{:?}", now[upper]);
    assert!(near(now[lower], [20.0, 0.0, -15.0]), "{:?}", now[lower]);
    form(&s).symmetry.as_ref().unwrap().validate_reflection(&form(&s).cage).unwrap();
}

#[test]
fn frozen_points_stay_also_where_all_others_move_by_one_turn() {
    let mut s = wing();
    let flat = form(&s).control_positions();
    let (frozen, beside) = (id(&s, [40.0, 10.0, 0.0]), id(&s, [40.0, -10.0, 0.0]));
    s.execute("form.prototype.freeze", &json!({"vertices":[frozen]})).unwrap();
    let steps = undo(&s);
    let nothing = "nothing moves: ";
    assert!(refusal(&mut s, json!({"type":"twist","axis":0,"from":0,"to":40,"angle":90,"vertices":[frozen]})).starts_with(nothing));
    // Every point lies past To: a quarter turn of the whole wing, but for the frozen point.
    let reply = deform(&mut s, json!({"type":"twist","axis":0,"from":-60,"to":-50,"angle":90}));
    let now = form(&s).control_positions();
    assert_eq!((now[frozen], undo(&s)), (flat[frozen], steps + 1));
    assert!(near(now[beside], [40.0, 0.0, -10.0]), "{:?}", now[beside]);
    // Ten points off the axis, one of them frozen.
    assert_eq!(reply["deform"], json!({"from":-60.0,"to":-50.0,"moved":9,"held":1}));
}

/// The guide inside a 3 by 3 Form Surface grid on a face of 10 by 10 mm stands 1 mm above the axis
/// (z up), at the end of the stretch: a quarter turn about X takes it 1 mm below in y.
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
    for points in ["control", "surface"] {
        let reply = deform(&mut s, json!({"type":"twist","line":line,"from":-5,"to":0,"angle":90,"points":points}));
        let now = form(&s).control_positions();
        assert!(near(now[4], [inside.x, inside.y - 1.0, inside.z - 1.0]), "{:?}", now[4]);
        assert!((0..9).filter(|&i| i != 4).all(|i| now[i] == flat[i]));
        assert_eq!(reply["deform"]["moved"], 1);
        s.execute("form.prototype.undo", &json!({})).unwrap();
    }
    let refused = refusal(&mut s, json!({"type":"twist","line":line,"from":-5,"to":0,"angle":90,"vertices":[0, 1, 2]}));
    assert!(refused.starts_with("nothing moves: "), "{refused}");
}

/// 90 degrees from x = 0 to x = 20 on a sheet of 40 by 40 mm: 45 degrees at x = 10. With surface
/// points the evaluated Form lies on the twist and its cage does not, with control points the
/// other way round.
#[test]
fn the_control_points_or_the_surface_points_land_on_the_twist() {
    for (points, on_cage) in [("control", true), ("surface", false)] {
        let mut s = sheet(40.0, 40.0, [4, 4]);
        let (cage, surface) = (form(&s).control_positions(), form(&s).surface.vertices.clone());
        deform(&mut s, json!({"type":"twist","axis":0,"from":0,"to":20,"angle":90,"points":points}));
        assert_eq!(undo(&s), 1);
        let (moved, shown) = (form(&s).control_positions(), &form(&s).surface.vertices);
        let onto = |from: &[Vec3], to: &[Vec3]| (0..25).all(|i| near(to[i], twisted(from[i], 20.0, 90.0)));
        assert_eq!([onto(&cage, &moved), onto(&surface, shown)], [on_cage, !on_cage], "{points}");
        // (10, 10, 0) lies on the flat sheet's surface too.
        let inside = cage.iter().position(|p| near(*p, [10.0, 10.0, 0.0])).unwrap();
        let place = if on_cage { moved[inside] } else { shown[inside] };
        assert!(near(place, [10.0, 7.071067812, 7.071067812]), "{points}: {place:?}");
    }
}

/// The corner face at x and y from 10 to 20 refined: its points move finer ones along, so the
/// points before the stretch are held by the solve.
#[test]
fn every_point_of_a_refined_form_lands_on_the_twist() {
    for points in ["control", "surface"] {
        let mut s = sheet(40.0, 40.0, [4, 4]);
        let corners = [id(&s, [10.0, 10.0, 0.0]), id(&s, [20.0, 20.0, 0.0])];
        let face = form(&s).logical.faces.iter().position(|face| corners.iter().all(|id| face.contains(id))).unwrap();
        s.execute("form.prototype.refine", &json!({"faces":[face]})).unwrap();
        let steps = undo(&s);
        let shown = |s: &Session| if points == "control" { form(s).control_positions() } else { form(s).surface.vertices.clone() };
        let flat = shown(&s);
        // From x = 15, inside the refined face: its nearer half stays, though it is finer.
        deform(&mut s, json!({"type":"twist","line":{"origin":[15, 0, 0],"dir":[1, 0, 0]},"from":0,"to":5,"angle":90,"points":points}));
        let now = shown(&s);
        let ids: Vec<usize> = (0..flat.len()).filter(|&i| form(&s).selectable_control(i)).collect();
        assert_eq!(ids.len(), 30);
        for i in ids {
            let from = flat[i] - Vec3::X * 15.0;
            let [x, y, z] = twisted(from, 5.0, 90.0);
            assert!(near(now[i], [x + 15.0, y, z]), "{points}: {:?} went to {:?}", flat[i], now[i]);
        }
        assert_eq!(undo(&s), steps + 1);
    }
}

/// A wall drawn up from a side of a hole in a refined sheet: the two points of its upper rim are the
/// Form's to work out. They are left out of a twist of the whole Form, and alone nothing moves.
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
    let refused = refusal(&mut s, json!({"type":"twist","axis":0,"from":-20,"to":-15,"angle":30,"vertices":[wall, wall + 1]}));
    assert!(refused.starts_with("nothing moves: "), "{refused}");
    let flat = form(&s).control_positions();
    let corner = flat.iter().take(wall).position(|p| near(*p, [9.375, 9.375, 0.0])).unwrap();
    deform(&mut s, json!({"type":"twist","axis":0,"from":-20,"to":-15,"angle":30}));
    let now = form(&s).control_positions();
    assert!(near(now[corner], [9.375, 8.118988160, 4.6875]), "{:?}", now[corner]);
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
    assert!(refused.ends_with("; 128 points would move and 161 would be held"), "{refused}");
    // As control points they need no solve.
    assert_eq!(deform(&mut s, json!({"type":"twist","axis":0,"from":0,"to":80,"angle":30}))["deform"]["moved"], 128);
}

#[test]
fn a_twist_of_nothing_and_an_empty_range_are_refused() {
    let mut s = wing();
    for given in [
        json!({"type":"twist","axis":0}),
        json!({"type":"twist","axis":0,"angle":0}),
        json!({"type":"twist","axis":0,"from":-60,"to":-50,"angle":720}),
        json!({"type":"twist","axis":0,"from":50,"to":60,"angle":30}),
        json!({"type":"twist","axis":0,"from":0,"to":40,"angle":30,"vertices":[id(&s, [40.0, 0.0, 0.0])]}),
    ] {
        let refused = refusal(&mut s, given);
        assert!(
            refused.starts_with("nothing moves: the angle is 0 or a whole number of turns, or the points lie before From or on the axis"),
            "{refused}"
        );
    }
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
/// Y. Its trailing corner (40, 10, 0) stands at (-5, 46, 7), and a quarter turn takes it to
/// (40, 0, 10), shown at (5, 46, 17).
#[test]
fn a_placed_form_twists_about_its_own_axis_as_shown() {
    let mut s = wing();
    s.execute("form.prototype.transform", &json!({"matrix":[[0,1,0,0],[-1,0,0,0],[0,0,1,0],[5,6,7,1]]})).unwrap();
    let corner = id(&s, [-5.0, 46.0, 7.0]);
    let [from, to] = super::deform_stretch(&s, Some(0), None, &[], false).unwrap();
    assert!((from + 40.0).abs() < 1e-9 && (to - 40.0).abs() < 1e-9, "{from} {to}");
    deform(&mut s, json!({"type":"twist","axis":0,"from":0,"to":40,"angle":90}));
    let now = form(&s).control_positions()[corner];
    assert!(near(now, [5.0, 46.0, 17.0]), "{now:?}");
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
