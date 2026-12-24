//! Interpolate: the points move until the surface passes through where they were.
//!
//! The values come from the limit rules of the surface. A point with n edges that is no rim,
//! crease or sharp point has its place at (n² p + 4 (sum of its edge neighbours) + (sum of the
//! points across its faces)) / (n (n + 5)); a corner of a cube, with n = 3, at
//! (9 p + 4 E + F) / 24. A rim point with the rim neighbours a and b has its place at
//! (a + 4 p + b) / 6.
use crate::Session;
use crate::forms_prototype::interpolate::THROUGH;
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
fn message(result: crate::Result<Value>) -> String {
    result.unwrap_err().to_string()
}
/// A box of `size` mm with one face a side: its eight corners are its points, each half the
/// size from the origin along every axis.
fn cube(size: f64) -> Session {
    let mut s = Session::default();
    s.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[size,size,size],"segments":[1,1,1],"levels":2})).unwrap();
    assert_eq!(form(&s).cage.points.len(), 8);
    s
}
/// A flat sheet of 4 by 4 faces of 10 mm about the origin.
fn sheet() -> Session {
    let mut s = Session::default();
    s.execute("form.prototype.create", &json!({"primitive":"plane","dimensions":[40,40,1],"segments":[4,4,1],"levels":1})).unwrap();
    assert_eq!(form(&s).cage.points.len(), 25);
    s
}
/// The point of the active Form at `at`.
fn id(s: &Session, at: [f64; 3]) -> usize {
    form(s).control_positions().iter().position(|p| p.dist(Vec3::new(at[0], at[1], at[2])) < 1e-9).unwrap()
}
fn near(point: Vec3, at: [f64; 3], tolerance: f64) -> bool {
    point.dist(Vec3::new(at[0], at[1], at[2])) < tolerance
}
/// The largest distance between the surface points of `ids` and `targets`.
fn off(s: &Session, ids: &[usize], targets: &[Vec3]) -> f64 {
    ids.iter().map(|&id| form(s).surface.vertices[id].dist(targets[id])).fold(0.0, f64::max)
}

#[test]
fn interpolate_brings_the_surface_through_every_point_in_one_undo_step_and_reopens() {
    // The corner (6, 6, 6) of a cube of 12 mm has the edge neighbours (-6, 6, 6), (6, -6, 6) and
    // (6, 6, -6), which add up to the corner, and across its faces three points that add up to
    // minus the corner: its place is (9 + 4 - 1) / 24 = half the corner, 3 √3 = 5.196 mm from
    // it. The cube of twice the size passes through: every corner moves by 6 √3 = 10.392 mm.
    let mut s = cube(12.0);
    let original = form(&s).control_positions();
    let all: Vec<usize> = (0..8).collect();
    assert!(original.iter().zip(&form(&s).surface.vertices).all(|(corner, place)| place.dist(*corner * 0.5) < 1e-9));
    let reply = s.execute("form.prototype.interpolate", &json!({})).unwrap();
    let told = &reply["interpolate"];
    assert_eq!([&told["points"], &told["held"], &told["moved"]], [&json!(8), &json!(0), &json!(8)], "{told}");
    assert!((told["largest_move"].as_f64().unwrap() - 10.392304845413264).abs() < 1e-6, "{told}");
    assert!((told["before"].as_f64().unwrap() - 5.196152422706632).abs() < 1e-6, "{told}");
    assert!(told["deviation"].as_f64().unwrap() <= THROUGH, "{told}");
    let doubled = form(&s).control_positions();
    assert!(original.iter().zip(&doubled).all(|(from, to)| to.dist(*from * 2.0) < THROUGH));
    // The surface the Form shows, at its display level, passes through the old corners.
    assert!(off(&s, &all, &original) < THROUGH);
    assert_eq!(undo(&s), 1);
    // The reply is the Form's state with the report, as its schema says.
    let schema = output_schema_for::<params::Reply>();
    let schema = schema.as_value();
    assert!(schema["properties"].get("interpolate").is_some());
    assert!(crate::schema::tests::conforms(schema, schema, &reply), "{reply}");
    assert_eq!(reply["points"], form(&s).inspect()["points"]);
    s.execute("form.prototype.undo", &json!({})).unwrap();
    assert_eq!(form(&s).control_positions(), original);
    s.execute("form.prototype.redo", &json!({})).unwrap();
    assert_eq!(form(&s).control_positions(), doubled);
    // Saved with the Form as any move of its points, and opened again as it was.
    let source = form(&s).definition();
    let feature = s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap()["feature"].as_u64().unwrap();
    let saved = solidcraft_io::write_design(s.doc.as_ref()).unwrap();
    let mut s = Session::new(solidcraft_io::read_design(&saved).unwrap());
    s.execute("form.edit", &json!({"feature":feature})).unwrap();
    assert_eq!(form(&s).definition(), source);
    assert!(off(&s, &all, &original) < THROUGH);
    // The points are the targets as they are now: a second Interpolate takes the cube of 24 mm,
    // whose surface passes through the corners of the first, and doubles it again.
    s.execute("form.prototype.interpolate", &json!({})).unwrap();
    assert!(original.iter().zip(&form(&s).control_positions()).all(|(from, to)| to.dist(*from * 4.0) < 1e-5));
}

#[test]
fn interpolate_moves_only_the_given_points_and_their_mirror_partners() {
    // One corner of a cube of 6 mm, by d along each axis: its place moves by 9 d / 24 and has
    // to move by half the corner, 1.5 mm, so d = 4 mm: (3, 3, 3) ends at (7, 7, 7), 4 √3 =
    // 6.928 mm away.
    let mut s = cube(6.0);
    let original = form(&s).control_positions();
    let corner = id(&s, [3.0, 3.0, 3.0]);
    let reply = s.execute("form.prototype.interpolate", &json!({"vertices":[corner]})).unwrap();
    let told = &reply["interpolate"];
    assert_eq!([&told["points"], &told["held"], &told["moved"]], [&json!(1), &json!(0), &json!(1)], "{told}");
    assert!((told["largest_move"].as_f64().unwrap() - 6.928203230275509).abs() < 1e-6, "{told}");
    let after = form(&s).control_positions();
    assert!(near(after[corner], [7.0, 7.0, 7.0], THROUGH), "{:?}", after[corner]);
    assert!((0..8).filter(|&i| i != corner).all(|i| after[i] == original[i]));
    assert!(off(&s, &[corner], &original) < THROUGH);
    // The other corners were not asked for: their places follow the corner that moved.
    let beside = id(&s, [-3.0, 3.0, 3.0]);
    assert!(off(&s, &[beside], &original) > 0.1);
    s.execute("form.prototype.undo", &json!({})).unwrap();
    // With the mirror about YZ the corner (-3, 3, 3) moves as (3, 3, 3) does, with the other x.
    // It is an edge neighbour of the first, so the place of (3, 3, 3) moves by
    // (9 dx - 4 dx) / 24 along x and by (9 + 4) d / 24 along y and z, and has to move by 1.5 mm
    // each: dx = 1.5 * 24 / 5 = 7.2 mm and dy = dz = 1.5 * 24 / 13 = 36/13 mm. The corners end
    // at (±10.2, 75/13, 75/13).
    s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
    let steps = undo(&s);
    let reply = s.execute("form.prototype.interpolate", &json!({"vertices":[corner]})).unwrap();
    assert_eq!([&reply["interpolate"]["points"], &reply["interpolate"]["moved"]], [&json!(2), &json!(2)]);
    let after = form(&s).control_positions();
    let up = 75.0 / 13.0;
    assert!(near(after[corner], [10.2, up, up], THROUGH), "{:?}", after[corner]);
    assert!(near(after[beside], [-10.2, up, up], THROUGH), "{:?}", after[beside]);
    assert!((0..8).filter(|&i| i != corner && i != beside).all(|i| after[i] == original[i]));
    assert!(off(&s, &[corner, beside], &original) < THROUGH);
    assert_eq!(undo(&s), steps + 1);
    form(&s).symmetry.as_ref().unwrap().validate_reflection(&form(&s).cage).unwrap();
}

#[test]
fn frozen_points_stay_and_the_surface_passes_through_the_others() {
    let mut s = cube(12.0);
    let original = form(&s).control_positions();
    let frozen = id(&s, [6.0, 6.0, 6.0]);
    let others: Vec<usize> = (0..8).filter(|&i| i != frozen).collect();
    s.execute("form.prototype.freeze", &json!({"vertices":[frozen]})).unwrap();
    let steps = undo(&s);
    // Only the frozen point: nothing to solve, and nothing changes.
    let before = form(&s).inspect();
    assert_eq!(
        message(s.execute("form.prototype.interpolate", &json!({"vertices":[frozen]}))),
        "nothing to interpolate: the points are frozen, or the Form derives them"
    );
    assert_eq!(form(&s).inspect(), before);
    // Seven corners are solved for, and seven places have one answer. The cube of twice the
    // size is none, its corner (12, 12, 12) is not where the frozen one stays. But pushing the
    // corners out and in by turns leaves every place where it is (9 - 4 * 3 + 3 = 0 for a
    // corner, its three edge neighbours and the three across its faces), so the doubled cube
    // with every corner moved by v = (6, 6, 6) toward or away by turns is another answer, and
    // it keeps the frozen corner at 2 (6, 6, 6) - v. Its edge neighbours end at 2 p + v, as
    // (-6, 6, 6) at (-6, 18, 18); the corners across its faces at 2 p - v, as (-6, -6, 6) at
    // (-18, -18, 6); the opposite corner at 2 (-6, -6, -6) + v, where it is. Six corners move,
    // by 12 √2 = 16.971 mm each.
    let reply = s.execute("form.prototype.interpolate", &json!({})).unwrap();
    let told = &reply["interpolate"];
    assert_eq!([&told["points"], &told["held"], &told["moved"]], [&json!(7), &json!(1), &json!(6)], "{told}");
    assert!((told["largest_move"].as_f64().unwrap() - 16.970562748477143).abs() < 1e-6, "{told}");
    let after = form(&s).control_positions();
    assert_eq!(after[frozen], original[frozen]);
    for &i in &others {
        let p = original[i];
        // How many of the corner's coordinates differ from the frozen corner's.
        let ended = match [p.x, p.y, p.z].iter().filter(|v| **v < 0.0).count() {
            1 => p * 2.0 + Vec3::new(6.0, 6.0, 6.0),
            2 => p * 2.0 - Vec3::new(6.0, 6.0, 6.0),
            _ => p,
        };
        assert!(after[i].dist(ended) < THROUGH, "{:?} is not {ended:?}", after[i]);
    }
    assert!(off(&s, &others, &original) < THROUGH);
    assert_eq!(undo(&s), steps + 1);
    assert_eq!(reply["frozen"], json!([frozen]));
}

#[test]
fn a_flat_sheet_stays_flat_and_points_on_the_surface_are_refused() {
    // On a flat, even sheet a point inside lies on the surface, and so does a point of a straight
    // side: (a + 4 p + b) / 6 = p with a and b at equal distances either way.
    let mut s = sheet();
    let original = form(&s).control_positions();
    let all: Vec<usize> = (0..25).collect();
    let height = original[0].z;
    let on: Vec<usize> = all.iter().copied().filter(|&i| original[i].x.abs() < 19.0 || original[i].y.abs() < 19.0).collect();
    assert_eq!(on.len(), 21);
    let before = form(&s).inspect();
    assert_eq!(message(s.execute("form.prototype.interpolate", &json!({"vertices":on}))), "the surface passes through these points already");
    assert_eq!(form(&s).inspect(), before);
    // The four corners do not: a corner's place is a sixth of the way to each of its two rim
    // neighbours 10 mm away, (10/6, 10/6) inside, 10 √2 / 6 = 2.357 mm from it. With every
    // point given the corners move outward: with its neighbours where they are, the corner at
    // (20, 20) would have to stand at (6 * 20 - 10 - 20) / 4 = 22.5 mm, and they move too.
    let reply = s.execute("form.prototype.interpolate", &json!({})).unwrap();
    let told = &reply["interpolate"];
    assert_eq!([&told["points"], &told["held"]], [&json!(25), &json!(0)], "{told}");
    assert!((told["before"].as_f64().unwrap() - 2.357022603955158).abs() < 1e-6, "{told}");
    let after = form(&s).control_positions();
    assert!(after.iter().all(|p| p.z == height));
    assert!(off(&s, &all, &original) < THROUGH);
    // The rim is solved from its own 16 points; by the sheet's mirror images the corner ends at
    // 2220 / 97 = 22.887 mm along x and y (derived at the feature's test of the same sheet).
    let corner = id_of(&original, [20.0, 20.0]);
    assert!((after[corner].x - 2220.0 / 97.0).abs() < THROUGH && (after[corner].y - 2220.0 / 97.0).abs() < THROUGH, "{:?}", after[corner]);
    // The sheet turns onto itself by a quarter about its middle point, which has no way to go.
    let middle = id_of(&original, [0.0, 0.0]);
    assert!(after[middle].dist(original[middle]) < 1e-9);
    assert_eq!(undo(&s), 1);
}
/// The point of `points` above (x, y).
fn id_of(points: &[Vec3], at: [f64; 2]) -> usize {
    points.iter().position(|p| (p.x - at[0]).abs() < 1e-9 && (p.y - at[1]).abs() < 1e-9).unwrap()
}

#[test]
fn a_placed_form_is_solved_in_its_own_frame() {
    // The cube of 12 mm moved by (5, 6, 7): its corner at (11, 12, 13) ends at twice the corner
    // from the cube's own middle, (17, 18, 19).
    let mut s = cube(12.0);
    s.execute("form.prototype.transform", &json!({"matrix":[[1,0,0,0],[0,1,0,0],[0,0,1,0],[5,6,7,1]]})).unwrap();
    let original = form(&s).control_positions();
    let corner = id(&s, [11.0, 12.0, 13.0]);
    s.execute("form.prototype.interpolate", &json!({})).unwrap();
    assert!(near(form(&s).control_positions()[corner], [17.0, 18.0, 19.0], THROUGH));
    assert!(off(&s, &(0..8).collect::<Vec<_>>(), &original) < THROUGH);
}

#[test]
fn interpolate_takes_more_points_than_a_surface_edit_and_a_refined_form_its_limit() {
    // A sheet of 17 by 17 points bent to a bowl: 289 points, more than the 256 a surface edit
    // solves at once.
    let mut s = Session::default();
    s.execute("form.prototype.create", &json!({"primitive":"plane","dimensions":[160,160,1],"segments":[16,16,1],"levels":1})).unwrap();
    let flat = form(&s).control_positions();
    assert_eq!(flat.len(), 289);
    let (all, bowl): (Vec<usize>, Vec<[f64; 3]>) = flat.iter().map(|p| [p.x, p.y, (p.x * p.x + p.y * p.y) / 100.0]).enumerate().unzip();
    s.execute("form.prototype.set_vertices", &json!({"vertices":all,"positions":bowl})).unwrap();
    let original = form(&s).control_positions();
    assert!(off(&s, &all, &original) > 1.0);
    let reply = s.execute("form.prototype.interpolate", &json!({})).unwrap();
    assert_eq!(reply["interpolate"]["points"], 289);
    assert!(off(&s, &all, &original) < THROUGH);
    assert_eq!(undo(&s), 2);
    s.execute("form.prototype.undo", &json!({})).unwrap();
    assert_eq!(form(&s).control_positions(), original);
    // Refined, the Form is solved as surface points are, 256 points at a time.
    s.execute("form.prototype.refine", &json!({"faces":[0]})).unwrap();
    let before = form(&s).inspect();
    let refused = message(s.execute("form.prototype.interpolate", &json!({})));
    assert!(
        refused.starts_with("Interpolate solves at most 256 points of a refined Form at a time, and ")
            && refused.ends_with(" would move: select fewer points"),
        "{refused}"
    );
    assert_eq!(form(&s).inspect(), before);
}

#[test]
fn a_refined_form_passes_through_its_given_points() {
    let mut s = sheet();
    let corners = [id(&s, [-10.0, -10.0, 0.0]), id(&s, [0.0, 0.0, 0.0])];
    let face = form(&s).logical.faces.iter().position(|face| corners.iter().all(|id| face.contains(id))).unwrap();
    s.execute("form.prototype.refine", &json!({"faces":[face]})).unwrap();
    // The middle of the refined face, lifted by 4 mm. It has four edges in its level, so its
    // place takes 16/36 of its own height: the surface is at 16/9 mm, and passes through 4 mm
    // when the point stands at 4 * 36/16 = 9 mm.
    let middle = id(&s, [-5.0, -5.0, 0.0]);
    s.execute("form.prototype.set_vertices", &json!({"vertices":[middle],"positions":[[-5,-5,4]]})).unwrap();
    let original = form(&s).control_positions();
    let below = form(&s).surface.vertices[middle];
    assert!(near(below, [-5.0, -5.0, 16.0 / 9.0], 1e-9), "{below:?}");
    let steps = undo(&s);
    let reply = s.execute("form.prototype.interpolate", &json!({"vertices":[middle]})).unwrap();
    let told = &reply["interpolate"];
    assert_eq!(told["points"], 1, "{told}");
    assert!((told["before"].as_f64().unwrap() - below.dist(original[middle])).abs() < 1e-9, "{told}");
    assert!(off(&s, &[middle], &original) < THROUGH);
    assert!(near(form(&s).control_positions()[middle], [-5.0, -5.0, 9.0], THROUGH), "{:?}", form(&s).control_positions()[middle]);
    assert_eq!(undo(&s), steps + 1);
    s.execute("form.prototype.undo", &json!({})).unwrap();
    assert_eq!(form(&s).control_positions(), original);
}

#[test]
fn interpolate_previews_applies_and_cancels_as_a_form_tool() {
    let mut s = cube(12.0);
    let original = form(&s).control_positions();
    s.execute("form.prototype.tool.begin", &json!({})).unwrap();
    // While a tool is open the command itself waits for it.
    assert_eq!(message(s.execute("form.prototype.interpolate", &json!({}))), "apply or cancel the active Form tool first");
    let preview = s.execute("form.prototype.tool.preview", &json!({"interpolate":{}})).unwrap();
    assert_eq!([&preview["interpolate"]["points"], &preview["tool_preview"]], [&json!(8), &json!(true)], "{preview}");
    let schema = output_schema_for::<params::Reply>();
    let schema = schema.as_value();
    assert!(crate::schema::tests::conforms(schema, schema, &preview), "{preview}");
    assert!(original.iter().zip(&form(&s).control_positions()).all(|(from, to)| to.dist(*from * 2.0) < THROUGH));
    // Every preview starts from the Form as the tool found it: one corner, not one more doubling.
    let corner = id_of_corner(&original);
    let preview = s.execute("form.prototype.tool.preview", &json!({"interpolate":{"vertices":[corner]}})).unwrap();
    assert_eq!(preview["interpolate"]["points"], 1);
    assert!(near(form(&s).control_positions()[corner], [14.0, 14.0, 14.0], THROUGH));
    s.execute("form.prototype.tool.cancel", &json!({})).unwrap();
    assert_eq!(form(&s).control_positions(), original);
    assert_eq!(undo(&s), 0);
    s.execute("form.prototype.tool.begin", &json!({})).unwrap();
    s.execute("form.prototype.tool.preview", &json!({"interpolate":{}})).unwrap();
    s.execute("form.prototype.tool.apply", &json!({})).unwrap();
    assert_eq!(undo(&s), 1);
    s.execute("form.prototype.undo", &json!({})).unwrap();
    assert_eq!(form(&s).control_positions(), original);
}
/// The corner of a cube of 12 mm at (6, 6, 6): alone it ends at 7/3 of itself, (14, 14, 14).
fn id_of_corner(points: &[Vec3]) -> usize {
    points.iter().position(|p| near(*p, [6.0, 6.0, 6.0], 1e-9)).unwrap()
}

#[test]
fn interpolate_refuses_in_words_what_it_cannot_do() {
    let mut s = Session::default();
    assert_eq!(message(s.execute("form.prototype.interpolate", &json!({}))), "no Form is being edited");
    let mut s = cube(12.0);
    let before = form(&s).inspect();
    for (given, refusal) in [
        (json!({"vertices":[8]}), "point 8 is not a point of this Form, or is listed twice"),
        (json!({"vertices":[1, 2, 1]}), "point 1 is not a point of this Form, or is listed twice"),
    ] {
        assert_eq!(message(s.execute("form.prototype.interpolate", &given)), refusal);
    }
    let unknown = message(s.execute("form.prototype.interpolate", &json!({"points":"surface"})));
    assert!(unknown.starts_with("invalid parameters for `form.prototype.interpolate`: `points`"), "{unknown}");
    assert_eq!(form(&s).inspect(), before);
    // The corners of a cube pushed out and in by turns, each the other way than its three
    // neighbours, leave every place on the surface where it is: 9 - 4 * 3 + 3 = 0. So no cage
    // brings the surface through corners that stand 0.5 mm off the cube in that pattern: the
    // 0.5 mm stay, whatever moves.
    let original = form(&s).control_positions();
    let turned: Vec<[f64; 3]> = original
        .iter()
        .map(|p| {
            let out = if (p.x * p.y * p.z) > 0.0 { 0.5 } else { -0.5 };
            [p.x + out, p.y, p.z]
        })
        .collect();
    s.execute("form.prototype.set_vertices", &json!({"vertices":(0..8).collect::<Vec<_>>(),"positions":turned})).unwrap();
    let before = form(&s).inspect();
    assert_eq!(
        message(s.execute("form.prototype.interpolate", &json!({}))),
        "Interpolate cannot bring the surface through these points: it would stay 0.500000 mm off one of them; select fewer points"
    );
    assert_eq!(form(&s).inspect(), before);
    // With one corner left out the pattern is no longer shared by all that move.
    let seven: Vec<usize> = (1..8).collect();
    let targets = form(&s).control_positions();
    s.execute("form.prototype.interpolate", &json!({"vertices":seven})).unwrap();
    assert!(off(&s, &seven, &targets) < THROUGH);
}

#[test]
fn a_box_of_one_face_a_side_with_one_corner_moved_takes_a_selection_or_an_edge_loop() {
    // The pattern no cage of a cube answers (its corners out and in by turns) is in every single
    // move: moving one corner of the eight by d is, for an eighth of d, that pattern. So with
    // the corner (6, 6, 6) moved by 8 mm along x the surface cannot be brought through all
    // eight corners: 1 mm stays at each of them.
    let mut s = cube(12.0);
    let corner = id(&s, [6.0, 6.0, 6.0]);
    s.execute("form.prototype.set_vertices", &json!({"vertices":[corner],"positions":[[14,6,6]]})).unwrap();
    let before = form(&s).inspect();
    assert_eq!(
        message(s.execute("form.prototype.interpolate", &json!({}))),
        "Interpolate cannot bring the surface through these points: it would stay 1.000000 mm off one of them; select fewer points"
    );
    assert_eq!(form(&s).inspect(), before);
    // The moved corner alone is solved. Its neighbours add up to (6, 6, 6) and the corners
    // across its faces to (-6, -6, -6), so its place is (9 (14, 6, 6) + 4 (6, 6, 6) - (6, 6, 6)) / 24
    // = (6, 3, 3), which misses it by (8, 3, 3). It moves by 24/9 of that, (64/3, 8, 8), to
    // (106/3, 14, 14).
    let targets = form(&s).control_positions();
    s.execute("form.prototype.interpolate", &json!({"vertices":[corner]})).unwrap();
    assert!(near(form(&s).control_positions()[corner], [106.0 / 3.0, 14.0, 14.0], THROUGH), "{:?}", form(&s).control_positions()[corner]);
    assert!(off(&s, &[corner], &targets) < THROUGH);
    // One edge loop more and the box has no such pattern: the same corner moved the same way,
    // and the surface comes through all twelve points.
    let mut s = Session::default();
    s.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[12,12,12],"segments":[2,1,1],"levels":2})).unwrap();
    assert_eq!(form(&s).cage.points.len(), 12);
    let corner = id(&s, [6.0, 6.0, 6.0]);
    s.execute("form.prototype.set_vertices", &json!({"vertices":[corner],"positions":[[14,6,6]]})).unwrap();
    let targets = form(&s).control_positions();
    let all: Vec<usize> = (0..12).collect();
    assert!(off(&s, &all, &targets) > 1.0);
    let reply = s.execute("form.prototype.interpolate", &json!({})).unwrap();
    assert_eq!(reply["interpolate"]["points"], 12, "{}", reply["interpolate"]);
    assert!(off(&s, &all, &targets) < THROUGH);
}

#[test]
fn a_form_surface_a_matched_form_and_edit_face_are_refused() {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"corner":[-2,-3,-1],"length":4,"width":6,"height":1,"body_name":"Support","operation":"new"})).unwrap();
    let body = s.model.state().body("Support").unwrap().body.clone();
    let top = (0..body.face_count()).find(|&i| body.planar_face(i).is_some_and(|plane| plane.normal().z > 0.99)).unwrap();
    // A Form Surface is drawn through its guide points.
    s.execute("form.surface", &json!({"body":"Support","face":top,"segments":[3,2],"continuity":0,"partition":false})).unwrap();
    let guides = form(&s).control_positions();
    let inner = guides[5] + Vec3::new(0.0, 0.0, 0.4);
    s.execute("form.prototype.set_vertices", &json!({"vertices":[5],"positions":[[inner.x,inner.y,inner.z]]})).unwrap();
    assert!(form(&s).surface.vertices[5].dist(inner) < 1e-9);
    let before = form(&s).inspect();
    assert_eq!(message(s.execute("form.prototype.interpolate", &json!({}))), "a Form Surface passes through its guide points already");
    assert_eq!(form(&s).inspect(), before);
    s.execute("form.prototype.close", &json!({})).unwrap();
    // Match keeps the rim on its support, and Interpolate would move it.
    s.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[4,6,1],"segments":[2,2,1],"levels":1})).unwrap();
    let centre = form(&s).cage.points.iter().position(|p| p.x.abs() < 1e-8 && p.y.abs() < 1e-8).unwrap();
    s.execute("form.prototype.set_vertices", &json!({"vertices":[centre],"positions":[[0,0,2]]})).unwrap();
    let rim = form(&s).cage.boundary_loops().unwrap().remove(0);
    s.execute("form.prototype.match", &json!({"body":"Support","face":top,"edge":[rim[0], rim[1]],"order":0,"tolerance":0.01})).unwrap();
    let before = form(&s).inspect();
    assert_eq!(message(s.execute("form.prototype.interpolate", &json!({}))), "detach Match before Interpolate");
    assert_eq!(form(&s).inspect(), before);
    s.execute("form.prototype.close", &json!({})).unwrap();
    // Edit Face in Form mode shows a face's control net as a cage: the face is built from the
    // net, not from the surface of a Form.
    s.execute("form.edit_face", &json!({"face":[0, 0, 0],"body":"Support","freeform":true})).unwrap();
    let before = form(&s).inspect();
    assert_eq!(
        message(s.execute("form.prototype.interpolate", &json!({}))),
        "Interpolate solves the surface of a Form; Edit Face moves the face's own control net: move its points, or Cancel"
    );
    assert_eq!(form(&s).inspect(), before);
}
